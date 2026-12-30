//! What the window, the command line and other programs on this computer ask Crowler, over HTTP on this computer
//! only. Every request needs the token from `engine.json`, which only the user can read, or the key of an app. An app
//! asks in the same words as the window, but only about its own things (see `guests`).

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::ensure;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Extension, FromRequestParts, Json, Path, Query, Request as Asked, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use crowler_core::automatic::is_automatic;
use crowler_core::collections::{EVERYTHING, is_folder};
use crowler_core::config::{Config, EXPLAINED, Llm as LlmSettings};
use crowler_core::index::Request;
use crowler_core::query::Filter;
use crowler_core::source::Done;
use crowler_core::{Group, Kind, Media, Millis, now, said};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::{BroadcastStream, UnboundedReceiverStream};

use crate::alike::Given;
use crate::answer::{self, Ask};
use crate::assistants::{self, Call};
use crate::batch::{Batch, Kept, Unfit};
use crate::collections;
use crate::engine::{Engine, Place, Whose};
use crate::guests::{Guests, Unknown, Wishes};
use crate::host::{Around, Listening};
use crate::intake::Intake;
use crate::lines::{self, Want};
use crate::open::placed;
use crate::llm::Message;
use crate::naget;
use crate::offline;
use crate::private;
use crate::same;
use crate::web::{self, Wanted};

type E = State<Arc<Engine>>;

/// What went wrong, said to the one who asked.
struct Wrong(StatusCode, String);
impl IntoResponse for Wrong {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
impl<T: Into<anyhow::Error>> From<T> for Wrong {
    fn from(e: T) -> Self {
        let e = e.into();
        let status = if e.is::<Unknown>() {
            StatusCode::UNAUTHORIZED
        } else if e.is::<Unfit>() {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        };
        Wrong(status, said(&e))
    }
}
fn none(what: &str) -> Wrong {
    Wrong(StatusCode::NOT_FOUND, format!("There is no such {what}."))
}
fn bad(what: impl Into<String>) -> Wrong {
    Wrong(StatusCode::BAD_REQUEST, what.into())
}
type Got = Result<Json<Value>, Wrong>;

/// Runs what takes a moment away from the threads that answer.
async fn apart<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, Wrong> {
    Ok(tokio::task::spawn_blocking(f).await??)
}

/// Who asks: whose things a request is about, for those that an app may make too.
struct Asks(Arc<Engine>, Whose);
impl FromRequestParts<Arc<Engine>> for Asks {
    type Rejection = Wrong;
    async fn from_request_parts(p: &mut Parts, e: &Arc<Engine>) -> Result<Self, Wrong> {
        p.extensions.get::<Whose>().map(|w| Asks(e.clone(), w.clone())).ok_or_else(|| Unknown.into())
    }
}
impl Asks {
    /// As `apart`, with the index it is about.
    async fn apart<T: Send + 'static>(self, f: impl FnOnce(&Engine, &Place) -> anyhow::Result<T> + Send + 'static) -> Result<T, Wrong> {
        apart(move || f(&self.0, &self.0.place(&self.1)?)).await
    }
}

#[derive(Clone)]
struct Door {
    e: Arc<Engine>,
    token: Arc<str>,
    /// With this an app connects, and can do nothing else.
    word: Arc<str>,
    port: u16,
}

const CONNECT: &str = "/v1/apps/connect";

/// Lets in only who has the token or an app's key, and came to this computer by its own name (a website that points its
/// name here is turned away).
async fn guard(State(d): State<Door>, h: HeaderMap, mut r: Asked, next: Next) -> Response {
    let said = |n: header::HeaderName| h.get(n).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let host = said(header::HOST);
    if host != format!("127.0.0.1:{}", d.port) && host != format!("localhost:{}", d.port) {
        return Wrong(StatusCode::FORBIDDEN, "Not here.".into()).into_response();
    }
    let given = said(header::AUTHORIZATION);
    let given = given.strip_prefix("Bearer ").unwrap_or_default();
    if same(&d.token, given) {
        r.extensions_mut().insert(Whose::User);
    } else if let Some(app) = d.e.guests.whose(given) {
        r.extensions_mut().insert(Whose::App(app));
    } else if r.uri().path() != CONNECT || !same(&d.word, given) {
        return Wrong(StatusCode::UNAUTHORIZED, "The key is missing or not known. Connect again (docs/apps.md), or take the token from engine.json, in Crowler's folder.".into()).into_response();
    }
    next.run(r).await
}
async fn only_the_user(Extension(w): Extension<Whose>, r: Asked, next: Next) -> Response {
    if matches!(w, Whose::User) { next.run(r).await } else { Wrong(StatusCode::FORBIDDEN, "An app can ask only for its own things.".into()).into_response() }
}

pub fn router(e: Arc<Engine>, token: &str, word: &str, port: u16) -> Router {
    let door = Door { e: e.clone(), token: token.into(), word: word.into(), port };
    for_all().merge(for_the_user().route_layer(from_fn(only_the_user))).layer(DefaultBodyLimit::max(200 << 20)).layer(from_fn_with_state(door, guard)).with_state(e)
}

/// What an app may ask as well. It is then about its own things.
fn for_all() -> Router<Arc<Engine>> {
    Router::new()
        .route(CONNECT, post(let_in))
        .route("/v1/apps/{id}", delete(let_go))
        .route("/v1/status", get(status))
        .route("/v1/search", get(search_by_address).post(search))
        .route("/v1/complete", get(complete))
        .route("/v1/item/{id}", get(item))
        .route("/v1/item/{id}/similar", get(similar))
        .route("/v1/similar", post(like))
        .route("/v1/item/{id}/opened", post(opened))
        .route("/v1/item/{id}/pin", post(pin))
        .route("/v1/item/{id}/picture", get(item_picture))
        .route("/v1/picture/{chunk}", get(picture))
        .route("/v1/look", post(async |State(e): E, b: axum::body::Bytes| -> Got { Ok(Json(json!({"picture": apart(move || e.look(&b)).await?}))) }))
        .route("/v1/sources", get(sources))
        .route("/v1/source/{id}", delete(forget))
        .route("/v1/ingest/{source}", post(ingest))
        .route("/v1/known", post(known))
        .route("/v1/embeddings", post(embeddings))
        .route("/v1/wake", post(async |State(e): E| -> Got {
            if let Some(m) = e.meaning() {
                std::thread::spawn(move || {
                    m.wake();
                    // what waited for it
                    e.bell.ring();
                });
            }
            Ok(Json(json!({})))
        }))
}

fn for_the_user() -> Router<Arc<Engine>> {
    Router::new()
        .route("/v1/apps", get(async |State(e): E| -> Got { Ok(Json(json!(apart(move || Ok(e.guests.list())).await?))) }))
        .route("/v1/apps/{id}", patch(switch))
        .route("/v1/events", get(events))
        .route("/v1/ask", post(ask))
        .route("/v1/naget", get(async |State(e): E| -> Got { Ok(Json(naget::account(&e).await?)) }))
        .route("/v1/sift", post(sift))
        .route("/v1/topics", post(add_topic))
        .route("/v1/topics/offer", post(async |State(e): E, Json(w): Json<offline::Wished>| -> Got { Ok(Json(offline::offer(&e, &w).await?)) }))
        .route("/v1/topic/{id}", post(fetch_topic).delete(remove_topic))
        .route("/v1/private", get(async |State(e): E| -> Got { Ok(Json(json!(apart(move || Ok(private::list(&e))).await?))) }).post(add_private))
        .route("/v1/private/{name}", delete(remove_private))
        .route("/v1/private/{name}/code", get(private_code))
        .route("/v1/web", post(async |State(e): E, Json(w): Json<Wanted>| -> Got { Ok(Json(json!(web::search(&e, &w).await?))) }))
        .route("/v1/grep", post(async |State(e): E, Json(w): Json<Want>| -> Got { Ok(Json(json!(apart(move || lines::find(&e, &w)).await?))) }))
        .route("/v1/item/{id}/label", post(label))
        .route("/v1/item/{id}/page/{n}", get(page))
        .route("/v1/item/{id}/page/{n}/marks", get(marks))
        .route("/v1/settings", get(async |State(e): E| -> Got { Ok(Json(json!(*e.ix.config()))) }).patch(set))
        .route("/v1/settings/explained", get(async || Json(json!({"groups": EXPLAINED, "plain": Config::default()}))))
        .route("/v1/key/{name}", get(has_key).put(set_key))
        .route("/v1/source/{id}", patch(source_do))
        .route("/v1/collections", get(async |State(e): E| -> Got { Ok(Json(json!(apart(move || collections::list(&e)).await?))) }).post(add_collection))
        .route("/v1/collections/{id}", get(collection).patch(change_collection).delete(remove_collection))
        .route("/v1/folders", get(folders))
        .route("/v1/automatic", get(automatic))
        .route("/v1/site/{id}", get(async |State(e): E, Path(id): Path<String>| -> Got { Ok(Json(json!(apart(move || e.crawler()?.status(&id)).await?))) }))
        .route("/v1/connect", post(connect))
        .route("/v1/assistants", get(async |State(e): E| -> Got { Ok(Json(apart(move || Ok(assistants::state(&e))).await?)) }))
        .route("/v1/assistants/{id}", post(hook))
        .route("/v1/assistants/ask", post(async |State(e): E, Json(c): Json<Call>| -> Got { Ok(Json(apart(move || Ok(assistants::answer(&e, c))).await?)) }))
        .route("/v1/update", get(async |State(e): E| -> Got { Ok(Json(e.update())) }).post(update))
        .route("/v1/llm/models", post(llm_models))
        .route("/v1/llm/try", post(llm_try))
        .route("/v1/pause", post(pause))
        .route("/v1/around", put(async |State(e): E, Json(a): Json<Around>| -> Got {
            *e.around.lock() = a;
            Ok(Json(json!({})))
        }))
        .route("/v1/tidy", post(async |State(e): E| -> Got { apart(move || crate::background::tidy(&e, &|| !e.ending.is())).await.map(|()| Json(json!({}))) }))
        .route("/v1/forget-use", post(async |State(e): E| -> Got { apart(move || { e.ix.store.forget_use()?; e.ix.reload() }).await.map(|()| Json(json!({}))) }))
        .route("/v1/calls", get(calls))
        .route("/v1/calls/{id}", post(async |State(e): E, Path(id): Path<u64>, Json(v): Json<Value>| -> Got {
            let heard = apart(move || Ok(e.host.answer(id, v))).await?;
            Ok(Json(json!({"heard": heard})))
        }))
        .route("/v1/stop", post(async |State(e): E| -> Got {
            e.ending.now();
            Ok(Json(json!({})))
        }))
}

// ---- other apps

#[derive(Deserialize)]
struct Newcomer {
    id: String,
    name: String,
    #[serde(flatten)]
    wishes: Wishes,
}
/// Lets an app in, and gives it its key. One that has its key says with this what changed about it.
async fn let_in(State(e): E, whose: Option<Extension<Whose>>, Json(n): Json<Newcomer>) -> Got {
    let name = n.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if !Guests::good_id(&n.id) {
        return Err(bad("The id of an app has up to 60 small letters, digits, and - _ . and begins with a letter or digit."));
    }
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(bad("The name of an app has up to 60 characters."));
    }
    if !Guests::good_ranking(&n.wishes.ranking) {
        return Err(bad("“ranking” has weights by their names, such as {\"fresh\": 1}."));
    }
    if let Some(Extension(Whose::App(own))) = whose {
        if *own != *n.id {
            return Err(Wrong(StatusCode::FORBIDDEN, "This key belongs to another app.".into()));
        }
        apart(move || e.guests.change(&n.id, &name, n.wishes)).await?;
        return Ok(Json(json!({})));
    }
    let key = apart(move || {
        let key = e.guests.connect(&n.id, &name, n.wishes)?;
        e.tell_status();
        Ok(key)
    });
    key.await?.map(|key| Json(json!({"key": key}))).ok_or_else(|| Wrong(StatusCode::FORBIDDEN, "The user has switched this app off in Crowler's settings.".into()))
}
#[derive(Deserialize)]
struct Switch {
    on: bool,
}
async fn switch(State(e): E, Path(id): Path<String>, Json(s): Json<Switch>) -> Got {
    if apart(move || e.guests.switch(&id, s.on)).await? { Ok(Json(json!({}))) } else { Err(none("app")) }
}
/// Forgets an app and all it handed in: the user's wish, or its own.
async fn let_go(State(e): E, Extension(w): Extension<Whose>, Path(id): Path<String>) -> Got {
    if matches!(&w, Whose::App(own) if **own != *id) {
        return Err(Wrong(StatusCode::FORBIDDEN, "This key belongs to another app.".into()));
    }
    if apart(move || e.guests.forget(&id)).await? { Ok(Json(json!({}))) } else { Err(none("app")) }
}

async fn status(a: Asks) -> Got {
    a.apart(|e, p| match p {
        Place::User(_) => e.status(),
        Place::App(g) => e.status_of(g),
    })
    .await
    .map(Json)
}
async fn sources(a: Asks) -> Got {
    a.apart(|e, p| {
        if let Place::User(_) = p {
            return Ok(json!(e.sources()?));
        }
        let mut n: std::collections::BTreeMap<String, u32> = Default::default();
        p.ix().store.counts()?.into_iter().for_each(|(s, _, k)| *n.entry(s).or_default() += k);
        Ok(json!(n.iter().map(|(id, items)| json!({"id": id, "items": items})).collect::<Vec<_>>()))
    })
    .await
    .map(Json)
}

/// As OpenAI asks for them.
#[derive(Deserialize)]
struct Embed {
    input: Value,
    /// "query" for what is searched for; everything else is something to be found.
    #[serde(default)]
    input_type: String,
    #[serde(default)]
    encoding_format: String,
    #[serde(default)]
    dimensions: Option<usize>,
}
/// Vectors for an app that does its own searching.
async fn embeddings(State(e): E, Extension(w): Extension<Whose>, Json(r): Json<Embed>) -> Got {
    let texts: Option<Vec<String>> = match r.input {
        Value::String(s) => Some(vec![s]),
        Value::Array(a) => a.into_iter().map(|x| if let Value::String(s) = x { Some(s) } else { None }).collect(),
        _ => None,
    };
    let texts = texts.filter(|t| (1..=2048).contains(&t.len())).ok_or_else(|| bad("“input” is a text or a list of up to 2048 texts."))?;
    let (question, packed) = (r.input_type == "query", r.encoding_format == "base64");
    // it is not wrong what was asked: it can be asked again later
    let (model, all) = apart(move || Ok(e.vectors_of(&w, &texts, question))).await?.map_err(|e| Wrong(StatusCode::SERVICE_UNAVAILABLE, said(&e)))?;
    let mut data = Vec::with_capacity(all.len());
    for (i, v) in all.into_iter().enumerate() {
        let mut v = v.ok_or_else(|| bad(format!("Text number {i} (from 0) cannot be read.")))?;
        if let Some(n) = r.dimensions.filter(|n| (1..v.len()).contains(n)) {
            v.truncate(n);
            let long = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
            v.iter_mut().for_each(|x| *x /= long);
        }
        let v = if packed { json!(base64::engine::general_purpose::STANDARD.encode(crate::frames::bytes(&v))) } else { json!(v) };
        data.push(json!({"object": "embedding", "index": i, "embedding": v}));
    }
    Ok(Json(json!({"object": "list", "data": data, "model": model, "usage": {"prompt_tokens": 0, "total_tokens": 0}})))
}

// ---- searching

async fn search(a: Asks, Json(mut r): Json<Request>) -> Got {
    let found = a.apart(move |e, p| {
        named(p, &mut r.filter)?;
        e.search(p, &r, Duration::from_millis(if r.typing { 250 } else { 4000 }))
    });
    Ok(Json(json!(found.await?)))
}
/// The user's collections go by their names too, folders by their paths, and one that is not there is said. An app knows
/// its own.
fn named(p: &Place, f: &mut Filter) -> anyhow::Result<()> {
    if let Place::User(e) = p {
        for some in [&mut f.collections, &mut f.not_in].into_iter().filter(|some| !some.is_empty()) {
            *some = e.ix.called(some, &[]).map_err(|err| Unfit(said(&err)))?;
        }
    }
    Ok(())
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ByAddress {
    q: String,
    kind: String,
    group: String,
    source: String,
    collection: String,
    limit: usize,
}
fn by_address(a: &ByAddress) -> Filter {
    let list = |s: &str| s.split(',').filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>();
    // (a folder may have a comma in its name, and so may a place)
    let one = is_folder(&a.collection) || is_automatic(&a.collection) && a.collection.contains(':');
    let collections = if one { vec![a.collection.clone()] } else { list(&a.collection) };
    Filter { kinds: list(&a.kind).iter().filter_map(|k| Kind::from_id(k)).collect(), groups: list(&a.group).iter().filter_map(|g| Group::from_id(g)).collect(), sources: list(&a.source), collections, ..Default::default() }
}
async fn search_by_address(who: Asks, Query(a): Query<ByAddress>) -> Got {
    let filter = by_address(&a);
    search(who, Json(Request { text: a.q, filter, limit: a.limit, ..Default::default() })).await
}

#[derive(Deserialize)]
struct Typed {
    text: String,
    #[serde(default)]
    most: usize,
}
async fn complete(a: Asks, Query(t): Query<Typed>) -> Got {
    Ok(Json(json!(a.apart(move |_, p| p.ix().complete(&t.text, if t.most == 0 { 6 } else { t.most.min(50) })).await?)))
}

async fn ask(State(e): E, Json(mut a): Json<Ask>) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, Wrong> {
    named(&Place::User(&e), &mut a.filter)?;
    let (to, from) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let out = to.clone();
        // the window went away: nobody reads on, and the model stops
        if let Err(err) = answer::answer(e, a, move |v| out.send(v).is_ok()).await {
            _ = to.send(json!({"error": said(&err)}));
        }
    });
    Ok(Sse::new(UnboundedReceiverStream::new(from).map(|v| Ok(Event::default().data(v.to_string())))).keep_alive(KeepAlive::default()))
}

/// Of some results the sentences that answer what was typed. For that their passages go to Naget: only when the user has
/// switched that on.
async fn sift(State(e): E, Json(w): Json<naget::Wanted>) -> Got {
    if !e.ix.config().naget.filter.results {
        return Err(bad("The context filter is off for results. Switch it on in Settings, under Answers."));
    }
    let (f, text) = (e.clone(), w.text.clone());
    let found = apart(move || naget::passages(&f, &w.text, &w.items[..w.items.len().min(20)])).await?;
    Ok(Json(json!(naget::sift(&e, &text, &found).await?)))
}

// ---- pages of the web about a subject

async fn add_topic(State(e): E, Json(new): Json<offline::New>) -> Got {
    let id = apart(move || offline::add(&e, new)).await?;
    Ok(Json(json!({"id": id})))
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Fetch {
    credits: Option<f64>,
}
async fn fetch_topic(State(e): E, Path(id): Path<String>, Json(f): Json<Fetch>) -> Got {
    if apart(move || offline::fetch(&e, &id, f.credits)).await? { Ok(Json(json!({}))) } else { Err(none("subject")) }
}
async fn remove_topic(State(e): E, Path(id): Path<String>) -> Got {
    if apart(move || offline::remove(&e, &id)).await? { Ok(Json(json!({}))) } else { Err(none("subject")) }
}

async fn add_private(State(e): E, Json(new): Json<private::New>) -> Got {
    let name = apart(move || private::add(&e, new)).await?;
    Ok(Json(json!({"name": name})))
}
/// What opens a collection on another computer: whoever has it and the account can read all of it.
async fn private_code(State(e): E, Path(name): Path<String>) -> Got {
    let code = apart(move || private::code_of(&e, &name)).await?;
    code.map(|c| Json(json!({"code": c}))).ok_or_else(|| none("private collection"))
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Everywhere {
    everywhere: bool,
}
async fn remove_private(State(e): E, Path(name): Path<String>, Query(q): Query<Everywhere>) -> Got {
    if apart(move || private::remove(&e, &name, q.everywhere)).await? { Ok(Json(json!({}))) } else { Err(none("private collection")) }
}

// ---- collections

async fn collection(State(e): E, Path(id): Path<String>) -> Got {
    apart(move || collections::one(&e, &id, &[])).await?.map(Json).ok_or_else(|| none("collection"))
}
async fn add_collection(State(e): E, Json(new): Json<Value>) -> Got {
    let made = apart(move || {
        let id = collections::add(&e, new, collections::ANYTHING)?;
        collections::one(&e, &id, &[])
    });
    Ok(Json(json!(made.await?)))
}
async fn change_collection(State(e): E, Path(id): Path<String>, Json(p): Json<Value>) -> Got {
    if id != EVERYTHING && e.ix.config().collection(&id).is_none() {
        return Err(none("collection"));
    }
    let now = apart(move || {
        collections::change(&e, &id, p, collections::ANYTHING)?;
        collections::one(&e, &id, &[])
    });
    Ok(Json(json!(now.await?)))
}
async fn remove_collection(State(e): E, Path(id): Path<String>) -> Got {
    if id == EVERYTHING {
        return Err(bad("“everything” cannot be removed: it is all that Crowler keeps."));
    }
    if apart(move || collections::remove(&e, &id, collections::ANYTHING)).await? { Ok(Json(json!({}))) } else { Err(none("collection")) }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Folders {
    r#in: String,
    least: Option<usize>,
    most: usize,
}
async fn folders(State(e): E, Query(f): Query<Folders>) -> Got {
    let most = if f.most == 0 { 100 } else { f.most.min(1000) };
    Ok(Json(json!(apart(move || collections::folders(&e, f.r#in.trim(), f.least, most)).await?)))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Sorts {
    r#in: String,
    /// Not in one, but anywhere: those that are called so.
    find: String,
    /// Also those that the user does not want to be offered.
    all: bool,
    most: usize,
}
async fn automatic(State(e): E, Query(s): Query<Sorts>) -> Got {
    let most = if s.most == 0 { 100 } else { s.most.min(1000) };
    let some = apart(move || if s.find.trim().is_empty() { collections::automatic(&e, s.r#in.trim(), &Filter::default(), s.all, most) } else { e.ix.offered_as(&s.find, &Filter::default(), most) });
    Ok(Json(json!(some.await?)))
}

// ---- items

#[derive(Default, Deserialize)]
#[serde(default)]
struct Which {
    from: u32,
    most: u32,
    /// With what the page says for programs to read as it was found, too.
    data: bool,
}
async fn item(a: Asks, Path(id): Path<u32>, Query(w): Query<Which>) -> Got {
    a.apart(move |_, p| {
        let ix = p.ix();
        let Some(i) = ix.store.item(id)? else { return Ok(None) };
        let chunks = ix.store.chunks_of(id, w.from, if w.most == 0 { 200 } else { w.most.min(5000) })?;
        let details = ix.store.details(id)?;
        let text = chunks.iter().filter(|_| !details.is_empty()).map(|c| c.text.as_str()).collect::<Vec<_>>().join("\n");
        let chunks: Vec<Value> = chunks.iter().map(|c| json!({"id": c.id, "ord": c.ord, "place": c.place, "text": c.text, "picture": c.media.is_some(), "page": c.page})).collect();
        let mut all = json!({"item": i, "group": i.kind.group(), "source_name": ix.source_name(&i.source), "chunks": chunks, "details": crowler_page::shown_details(&details, &text)});
        if w.data {
            all["data"] = details.into();
        }
        Ok(Some(all))
    })
    .await?
    .map(Json)
    .ok_or_else(|| none("item"))
}

/// Things like one that Crowler has, or like a file or a text that it need not have.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Like {
    id: u32,
    /// A file on this computer, by its path.
    path: String,
    /// A file that is handed over.
    file: Option<Kept>,
    text: String,
    filter: Filter,
    limit: usize,
}
async fn similar(who: Asks, Path(id): Path<u32>, Query(w): Query<ByAddress>) -> Got {
    like(who, Json(Like { id, filter: by_address(&w), limit: w.limit, ..Default::default() })).await
}
async fn like(a: Asks, Json(mut l): Json<Like>) -> Got {
    let found = a.apart(move |e, p| {
        named(p, &mut l.filter)?;
        let limit = if l.limit == 0 { 30 } else { l.limit.min(200) };
        let given = match (l.file, l.path.trim()) {
            (Some(f), _) => Given::Handed(f.name, STANDARD.decode(f.data).map_err(|_| Unfit("The `data` of `file` is not Base64.".into()))?),
            (_, path) if !path.is_empty() => {
                ensure!(matches!(p, Place::User(_)), Unfit("An app hands over the file itself, in `file`: its `name`, and its `data` in Base64.".into()));
                Given::File(placed(path, None).ok_or_else(|| Unfit("Say in `path` the whole path of a file, or one that begins with ~.".into()))?)
            }
            _ if l.id > 0 => return p.ix().similar(l.id, &l.filter, limit),
            _ => Given::Text(l.text),
        };
        e.like(p, given, &l.filter, limit)
    });
    Ok(Json(json!(found.await?)))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Words {
    words: String,
}
async fn opened(a: Asks, Path(id): Path<u32>, Json(w): Json<Words>) -> Got {
    a.apart(move |_, p| p.ix().opened(id, &w.words)).await?;
    Ok(Json(json!({})))
}
async fn pin(a: Asks, Path(id): Path<u32>, Json(s): Json<Switch>) -> Got {
    a.apart(move |_, p| p.ix().pin(id, s.on)).await?;
    Ok(Json(json!({})))
}
#[derive(Deserialize)]
struct Label {
    #[serde(default)]
    category: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    summary: String,
}
async fn label(State(e): E, Path(id): Path<u32>, Json(l): Json<Label>) -> Got {
    // 3: by the user, and never written over
    apart(move || e.ix.store.label(id, 0, 3, &l.category, &l.keywords, &l.summary)).await?;
    Ok(Json(json!({})))
}

fn shown(b: Vec<u8>) -> Response {
    let mime = if b.starts_with(b"RIFF") { "image/webp" } else { "image/jpeg" };
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=86400")], b).into_response()
}
async fn picture(a: Asks, Path(chunk): Path<u64>, Query(w): Query<Which>) -> Result<Response, Wrong> {
    let most = if w.most == 0 { 360 } else { w.most.clamp(32, 4096) };
    let got = a.apart(move |e, p| {
        let ix = p.ix();
        let Some(c) = ix.store.chunks(&[chunk])?.pop() else { return Ok(None) };
        let Some(i) = ix.store.item(c.item)? else { return Ok(None) };
        let m = match c.media {
            None if i.kind == Kind::Video => ix.store.media_beside(&c)?.or(ix.store.media_of(i.id)?),
            m => m,
        };
        m.map(|m| p.thumbs().get(&i, &m, &ix.kept(), most, &e.tools)).transpose()
    })
    .await?;
    got.map(shown).ok_or_else(|| none("picture"))
}
async fn item_picture(a: Asks, Path(id): Path<u32>, Query(w): Query<Which>) -> Result<Response, Wrong> {
    let most = if w.most == 0 { 360 } else { w.most.clamp(32, 4096) };
    let got = a.apart(move |e, p| {
        let ix = p.ix();
        let (Some(i), Some(m)) = (ix.store.item(id)?, ix.store.media_of(id)?) else { return Ok(None) };
        p.thumbs().get(&i, &m, &ix.kept(), most, &e.tools).map(Some)
    })
    .await?;
    got.map(shown).ok_or_else(|| none("picture"))
}

/// One page of a document, as it looks.
async fn page(State(e): E, Path((id, n)): Path<(u32, u32)>, Query(w): Query<Which>) -> Result<Response, Wrong> {
    let most = if w.most == 0 { 1000 } else { w.most.clamp(32, 4096) };
    let got = apart(move || {
        let Some(i) = e.ix.store.item(id)?.filter(|i| crowler_files::has_pages(&i.open) && n > 0) else { return Ok(None) };
        e.thumbs.get(&i, &Media::PdfPage(i.open.clone(), n), &e.ix.kept(), most, &e.tools).map(Some)
    })
    .await?;
    got.map(shown).ok_or_else(|| none("page"))
}

/// Where these words are on a page: left, top, width and height of each, from 0 to 1.
async fn marks(State(e): E, Path((id, n)): Path<(u32, u32)>, Query(w): Query<Words>) -> Got {
    let got = apart(move || {
        let Some(i) = e.ix.store.item(id)? else { return Ok(vec![]) };
        // a page of a document, or the picture that is all there is of it
        let of = if crowler_files::has_pages(&i.open) && n > 0 { Some(Media::PdfPage(i.open.clone(), n)) } else { e.ix.store.media_of(id)? };
        let words: Vec<String> = w.words.split_whitespace().take(40).map(String::from).collect();
        of.map_or(Ok(vec![]), |m| crowler_files::marks(&m, &e.ix.kept(), &words, &e.tools))
    })
    .await?;
    Ok(Json(json!(got)))
}

// ---- settings and sources

async fn set(State(e): E, Json(p): Json<Value>) -> Got {
    e.ix.config().patched(&p).and_then(|c| if p["collections"].is_null() { Ok(()) } else { c.check_collections() }).map_err(|e| bad(said(&e)))?;
    Ok(Json(json!(*apart(move || e.change_settings(&p)).await?)))
}

async fn has_key(Path(name): Path<String>) -> Got {
    Ok(Json(json!({"set": apart(move || crate::keys::get(&name)).await?.is_some()})))
}
#[derive(Deserialize)]
struct Key {
    key: String,
}
async fn set_key(State(e): E, Path(name): Path<String>, Json(k): Json<Key>) -> Got {
    apart(move || {
        crate::keys::set(&name, k.key.trim())?;
        e.lately.forget();
        if e.ix.config().meaning.api.key == name {
            e.set_meaning();
        }
        if e.ix.config().web.key == name {
            offline::go_on(&e);
            private::go_on(&e);
        }
        Ok(())
    })
    .await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Do {
    #[serde(rename = "do")]
    what: String,
}
async fn source_do(State(e): E, Path(id): Path<String>, Json(d): Json<Do>) -> Got {
    match d.what.as_str() {
        "read" => {
            if !e.board.now(&id) {
                return Err(bad("This source is switched off."));
            }
        }
        "stop" => {
            apart(move || Ok(e.board.stop(&id, Duration::from_secs(20)))).await?;
        }
        _ => return Err(bad("“read” or “stop”")),
    }
    Ok(Json(json!({})))
}
/// Takes everything of a source out of the index.
async fn forget(a: Asks, Path(id): Path<String>) -> Got {
    let n = a.apart(move |e, p| {
        if let Place::App(g) = p {
            let n = g.ix.remove_source(&id)?;
            return g.settle().map(|()| n);
        }
        e.take_out(&id)
    })
    .await?;
    Ok(Json(json!({"removed": n})))
}

/// Other programs hand in items of their own.
async fn ingest(a: Asks, Path(source): Path<String>, Json(mut b): Json<Batch>) -> Got {
    if source.is_empty() || source.len() > 60 || !source.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)) {
        return Err(bad("The name of a source has only letters, digits, and - _ ."));
    }
    let (warnings, _, taken) = a
        .apart(move |e, p| {
            if let Place::User(e) = p {
                let c = e.ix.config();
                for i in b.items.iter_mut().filter(|i| !i.collections.is_empty()) {
                    i.collections = c.collections_called(&i.collections, &[]).map_err(|err| Unfit(said(&err)))?;
                    if let Some(f) = i.collections.iter().find(|c| is_folder(c)) {
                        return Err(Unfit(format!("“{f}” is a folder. What you hand in can be in collections that somebody made.")).into());
                    }
                    i.collections.retain(|id| id != EVERYTHING);
                }
            }
            let stop = AtomicBool::new(false);
            let mut out = Intake::into(e, p.ix(), &source, &p.ix().source_name(&source), &stop)?;
            let how = Ok(b.end().unwrap_or(Done::Part));
            if let Err(mistake) = b.take(e, &mut out) {
                // what comes before it is kept
                out.write()?;
                p.settle()?;
                return Err(mistake);
            }
            let done = out.finish(&how)?;
            p.settle().map(|()| done)
        })
        .await?;
    Ok(Json(json!({"taken": taken, "warnings": warnings})))
}

#[derive(Deserialize)]
struct Known {
    source: String,
    ids: Vec<String>,
}
/// Which of these items are kept, with the version they were handed in with: what did not change need not be read.
async fn known(a: Asks, Json(k): Json<Known>) -> Got {
    let found = a.apart(move |_, p| {
        let store = &p.ix().store;
        let Some(src) = store.source_of(&k.source)? else { return Ok(Default::default()) };
        k.ids.into_iter().filter_map(|id| store.version(src, &id).map(|v| v.map(|v| (id, v.1))).transpose()).collect::<anyhow::Result<std::collections::HashMap<_, _>>>()
    })
    .await?;
    Ok(Json(json!(found)))
}

#[derive(Deserialize)]
struct Connect {
    with: serde_json::Map<String, Value>,
    secret: String,
}
/// Puts Crowler among the tools of an assistant, or takes it out again. The first one connected opens the door for them.
async fn hook(State(e): E, Path(id): Path<String>, Json(d): Json<Do>) -> Got {
    if !matches!(d.what.as_str(), "connect" | "disconnect") {
        return Err(bad("“connect” or “disconnect”"));
    }
    let all = apart(move || {
        assistants::hook(&e, &id, d.what == "connect")?;
        Ok(assistants::state(&e))
    });
    Ok(Json(all.await?))
}

/// Tries a password or an address before the account is kept.
async fn connect(State(e): E, Json(c): Json<Connect>) -> Got {
    let name = apart(move || {
        let own = crate::mail::own(&c.with).ok_or_else(|| anyhow::anyhow!("This is not read by the engine."))?;
        crate::mail::check(&e, &own, &c.secret)
    })
    .await?;
    Ok(Json(json!({"name": name})))
}

/// New versions of Crowler. The app itself ends and has a helper put one in place ("install" says how).
async fn update(State(e): E, Json(d): Json<Do>) -> Got {
    match d.what.as_str() {
        "look" => e.look_for_new().await,
        "fetch" => e.fetch_new(),
        "stop" => e.versions.stop(),
        "up" => {
            let e = e.clone();
            apart(move || e.versions.up()).await?;
        }
        "install" => return Ok(Json(apart(move || e.versions.plan()).await.map(|(helper, plan)| json!({"helper": helper, "plan": plan}))?)),
        _ => return Err(bad("“look”, “fetch”, “stop”, “up” or “install”")),
    }
    Ok(Json(e.update()))
}

/// The settings as they would be with these changes, to try them before they are kept.
fn tried(e: &Engine, p: &Value) -> Result<LlmSettings, Wrong> {
    e.ix.config().patched(&json!({"llm": p})).map(|c| c.llm).map_err(|e| bad(said(&e)))
}
async fn llm_models(State(e): E, Json(p): Json<Value>) -> Got {
    let c = tried(&e, &p)?;
    Ok(Json(json!(e.llm.models(&c).await.map_err(|e| bad(said(&e)))?)))
}
async fn llm_try(State(e): E, Json(p): Json<Value>) -> Got {
    let c = tried(&e, &p)?;
    let t = std::time::Instant::now();
    let said = e.llm.chat(&c, &c.model, &[Message::user("Answer with one word: what colour is a clear sky?")], None, |_| true).await.map_err(|e| bad(said(&e)))?;
    Ok(Json(json!({"said": said.chars().take(200).collect::<String>(), "ms": t.elapsed().as_millis() as u64})))
}

#[derive(Deserialize)]
struct Pause {
    /// 0 goes on, below zero waits until told to go on.
    minutes: i64,
}
async fn pause(State(e): E, Json(p): Json<Pause>) -> Got {
    e.pause(if p.minutes < 0 { Millis::MAX } else if p.minutes == 0 { 0 } else { now() + p.minutes * 60_000 });
    if p.minutes == 0 {
        e.fetch_model();
    } else {
        e.board.stop_all();
    }
    Ok(Json(json!({})))
}

// ---- telling and calling

async fn events(State(e): E) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    e.tell_status();
    let hears = e.listen();
    if let Some(t) = e.news.lock().take() {
        e.tell("trouble", json!(t));
    }
    let s = BroadcastStream::new(hears).filter_map(|m| async { m.ok().map(|m| Ok(Event::default().data(m))) });
    Sse::new(s).keep_alive(KeepAlive::default())
}

/// What the app is asked to do (see `host`), for as long as it listens.
async fn calls(State(e): E) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let s = BroadcastStream::new(e.host.listen());
    let here = Listening::new(e);
    let s = s.filter_map(move |m| {
        let _here = &here;
        std::future::ready(m.ok().map(|m| Ok(Event::default().data(m))))
    });
    Sse::new(s).keep_alive(KeepAlive::default())
}
