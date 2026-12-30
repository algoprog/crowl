//! Every setting, in one file people can read and edit (`settings.json`). What the file leaves out has the value
//! here, an unknown name is kept but ignored, and a change is picked up while Crowler runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::model::Group;

/// A group of settings: its name, what it is for, and of each setting the name, the type and what it does.
pub type Explained = (&'static str, &'static str, &'static [(&'static str, &'static str, &'static str)]);

macro_rules! settings {
    ($($(#[doc = $doc:literal])* $name:ident { $($(#[doc = $fdoc:literal])* $field:ident: $ty:ty = $def:expr),* $(,)? })*) => {
        /// Every setting explained, for the settings window. The words are the comments below.
        pub const EXPLAINED: &[Explained] = &[$((stringify!($name), concat!($($doc),*), &[$((stringify!($field), stringify!($ty), concat!($($fdoc),*))),*])),*];
        $(
            $(#[doc = $doc])*
            #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
            #[serde(default)]
            pub struct $name { $($(#[doc = $fdoc])* pub $field: $ty),* }
            impl Default for $name {
                fn default() -> Self { $name { $($field: $def),* } }
            }
        )*
    };
}

settings! {
    Config {
        look: Look = Look::default(),
        ranking: Ranking = Ranking::default(),
        indexing: Indexing = Indexing::default(),
        meaning: Meaning = Meaning::default(),
        files: Files = Files::default(),
        browsers: Browsers = Browsers::default(),
        /// Apps on this computer that are read, by their id ("messages", "whatsapp"). Nothing is read until it is switched on here.
        apps: BTreeMap<String, AppSource> = BTreeMap::new(),
        /// Websites Crowler reads by itself.
        sites: Vec<Site> = vec![],
        /// Online accounts, each signed in to once in a Crowler window.
        accounts: Vec<Account> = vec![],
        llm: Llm = Llm::default(),
        labels: Labels = Labels::default(),
        ask: Ask = Ask::default(),
        web: Web = Web::default(),
        naget: Naget = Naget::default(),
        assistants: Assistants = Assistants::default(),
        grep: Grep = Grep::default(),
        /// Own entries for the menu of a result, and own searches.
        actions: Vec<Action> = vec![],
        web_searches: Vec<WebSearch> = vec![],
        updates: Updates = Updates::default(),
        /// Parts of all that is kept, each with places and settings of its own. All is in "everything", which needs no entry
        /// here: its places and settings are those of this file.
        collections: Vec<Collection> = vec![],
    }

    /// A part of all that is kept. What lies in several of them is read, kept and learned once.
    Collection {
        /// Made from its name and never changed: whoever asks for it goes by this.
        id: String = String::new(),
        name: String = String::new(),
        /// What is in it, in a line: for you, and for AI assistants that choose where to look.
        about: String = String::new(),
        /// The collection that this one is a part of, by its id: who looks in that one looks in this one too. What a part
        /// does not say itself, it takes from there. Empty: it is a part of none.
        part_of: String = String::new(),
        /// Folders that are read for it. "~" is the home folder.
        folders: Vec<String> = vec![],
        /// Left out of them, as in a .gitignore, beside what is left out everywhere.
        skip: Vec<String> = vec![],
        /// Only files that fit one of these, as in a .gitignore ("*.pdf"). Empty: all. Without folders of its own, those
        /// of the one it is a part of are looked through for them, or those of everything.
        only: Vec<String> = vec![],
        /// Whole sources that belong to it, by id ("web:docs", "slack", "apple-notes").
        sources: Vec<String> = vec![],
        /// Found only when this collection is asked for.
        apart: bool = false,
        /// AI assistants may find what is in it.
        assistants: bool = true,
        /// What is set otherwise for it, written as in this file: some of "files", "indexing" and "ranking". Of what is in
        /// several collections, the first of them that has a setting says how it is.
        settings: Map<String, Value> = Map::new(),
    }

    /// The window and its keys.
    Look {
        /// "system", "dark" or "light".
        theme: String = "system".into(),
        accent: String = "#d4b158".into(),
        /// "roomy" or "tight" rows.
        rows: String = "roomy".into(),
        /// Folders with at least so many things in them are offered where one chooses a collection, and named to AI
        /// assistants: each folder can be searched like a collection. 0: none is offered.
        folders_from: u32 = 25,
        /// Collections that are there by themselves, one for each sort of thing: emails, messages, documents, images…
        /// Each has parts by app, account, place and folder. Off: they are not offered.
        automatic: bool = true,
        /// Those of them that are not offered, by id ("code", "audio").
        automatic_off: Vec<String> = vec![],
        /// Text size, 1 is normal.
        scale: f32 = 1.0,
        /// "top" or "center" of the screen the pointer is on.
        position: String = "top".into(),
        preview: bool = true,
        /// Opens Crowler from anywhere.
        shortcut: String = "Alt+Space".into(),
        /// Opens the picture wall from anywhere. Empty: only from the search window.
        wall_shortcut: String = String::new(),
        /// Keys inside the window, by what they do; the rest keep their defaults.
        keys: BTreeMap<String, String> = BTreeMap::new(),
        /// Which tabs show, in order. Empty: those that have something.
        tabs: Vec<String> = vec![],
        /// Own styles, added after Crowler's.
        css: String = String::new(),
        /// Starts Crowler when you log in. It then waits in the background until you call it.
        start_at_login: bool = true,
        /// Also stays in the Dock (macOS) or the taskbar.
        in_dock: bool = false,
        close_on_blur: bool = true,
        /// What to show before anything is typed: "recent", "used" or "nothing".
        start_with: String = "used".into(),
        /// Opened again within so many seconds, the window still has what was typed.
        remember_seconds: u32 = 90,
    }

    /// How results are ordered. Each weight is 0 (off) to 2 (counts double); 1 is normal.
    Ranking {
        /// The same words.
        words: f32 = 1.0,
        /// The same meaning.
        meaning: f32 = 1.0,
        /// How often and how lately it was opened, here or in its own app.
        used: f32 = 1.0,
        /// How new it is.
        fresh: f32 = 1.0,
        /// What was picked before for the same words.
        picked: f32 = 1.0,
        /// Items of the people written to most.
        people: f32 = 1.0,
        /// Pinned in Crowler, or starred where it comes from.
        pinned: f32 = 1.0,
        /// More of one place in a row counts less, so that one busy chat does not fill the list.
        variety: f32 = 1.0,
        /// By source id ("files", "slack"), 0 (never first) to 2.
        sources: BTreeMap<String, f32> = BTreeMap::new(),
        /// By kind ("mail", "image"), 0 to 2.
        kinds: BTreeMap<String, f32> = BTreeMap::new(),
        /// Days after which newness counts half, by kind; "other" for the rest.
        half_life_days: BTreeMap<String, f32> = [("message", 21.0), ("mail", 45.0), ("event", 14.0), ("page", 30.0), ("other", 180.0)].map(|(k, v)| (k.to_string(), v)).into(),
    }

    Indexing {
        /// How long texts are cut into passages: "auto" minds headings, tables, code and pages, and adds an overview
        /// of long documents; "length" only counts characters.
        passages: String = "auto".into(),
        /// Longest passage, in characters.
        passage: usize = 1400,
        /// How much of the passage before is repeated.
        overlap: usize = 160,
        /// Read the words in pictures and scanned pages.
        read_pictures: bool = true,
        /// Also read documents attached to mails and messages.
        attachments: bool = true,
        /// Pages of documents also looked at as pictures: "auto" (scans, and pages with figures), "all" or "none".
        pages_as_pictures: String = "auto".into(),
        /// The most pages of one document looked at as pictures.
        page_pictures: u32 = 40,
        /// The most pictures a film is remembered by: its key moments, with the words that are to be read in them.
        /// Short films and those in which little happens get fewer. 0: only what its name and tags say.
        video_pictures: u32 = 100,
        /// Squares a photo and a page are looked at with. More sees finer detail and takes longer.
        photo_tokens: u32 = 384,
        page_tokens: u32 = 1024,
        /// What is also learned by what it means, by kind ("mail", "code"); "data" is logs, lists and long tables. What
        /// is not named here is learned. The rest is found by its words: learning takes the longest of all, and code
        /// and data are many.
        learn: BTreeMap<String, bool> = [("code", false), ("data", false)].map(|(k, v)| (k.to_string(), v)).into(),
        /// "gentle", "normal" or "fast".
        speed: String = "normal".into(),
        /// Heavy work waits while on battery.
        pause_on_battery: bool = true,
        /// While the disk has less room than so many megabytes, nothing new is taken in.
        keep_free_mb: u64 = 1024,
    }

    /// The model that turns text and pictures into meaning.
    Meaning {
        /// "local" (on this computer), "api" (a server that speaks OpenAI's embeddings) or "off".
        with: String = "local".into(),
        /// Files on Hugging Face, for "local". After an @ stands the exact version, so that what is fetched is what was
        /// tried; without it, the newest.
        repo: String = "algoprog/jina-embeddings-v5.1-omni-nano-retrieval-Q4-GGUF@cbd2b40acb89802f18d2c696ea72eaecccc28277".into(),
        model: String = "jina-embeddings-v5.1-omni-nano-retrieval-Q4_K_M.gguf".into(),
        vision: String = "jina-embeddings-v5.1-omni-nano-retrieval-vision-mmproj-F16.gguf".into(),
        /// Or files already on this computer.
        model_path: String = String::new(),
        vision_path: String = String::new(),
        gpu: bool = true,
        /// Minutes without a search or anything to learn after which the model leaves the memory. It is back within
        /// about a second. 0: never.
        rest_minutes: u32 = 2,
        /// What the model wants before a question and before a passage.
        query_prefix: String = "Query: ".into(),
        passage_prefix: String = "Document: ".into(),
        /// Numbers kept of each vector. Fewer is smaller and faster, and a little less exact. 0: all.
        dims: usize = 0,
        /// Bits each of them is kept in, 1 to 8. With 2 the order of results is as good as with whole numbers.
        bits: usize = 2,
        api: MeaningApi = MeaningApi::default(),
        /// What it is told about each item beside its text.
        about: About = About::default(),
        /// "auto" compares a question with every vector while there are fewer than `quick_from`. More are sorted, so that
        /// near ones lie together, and a question reads only the nearest of them. "exact" compares with every one however
        /// many there are, "quick" takes the short way from the start.
        search: String = "auto".into(),
        quick_from: usize = 100_000,
    }

    MeaningApi {
        base_url: String = "http://127.0.0.1:8000/v1".into(),
        model: String = String::new(),
        /// Name of the key in the system's keychain.
        key: String = String::new(),
        /// It takes pictures too (as data addresses).
        pictures: bool = false,
        /// Requests it gets at the same time while things are learned, each with up to 32 passages or a picture. A
        /// server with a good graphics card does more of them in the same time.
        at_once: usize = 4,
    }

    About {
        kind: bool = true,
        source: bool = true,
        place: bool = true,
        people: bool = true,
        date: bool = true,
        /// When it came to Crowler, if it has no date of its own or a much older one.
        added: bool = true,
        category: bool = true,
    }

    Files {
        on: bool = true,
        /// Folders to read. "~" is the home folder.
        folders: Vec<String> = ["~/Desktop", "~/Documents", "~/Downloads", "~/Pictures", if cfg!(target_os = "macos") { "~/Movies" } else { "~/Videos" }].map(String::from).into(),
        /// Left out, as in a .gitignore.
        skip: Vec<String> = ["node_modules", "bower_components", "site-packages", "target", "DerivedData", "Pods", "__pycache__", ".venv", "venv", "~/go/pkg", "*.photoslibrary", "*.app", "*.tmp", "*.crdownload", "*.part", "~$*", "~/Library", "Caches"].map(String::from).into(),
        /// Also mind .gitignore files, and leave out caches and installed packages that say what they are.
        gitignore: bool = true,
        hidden: bool = false,
        /// Larger files are found by name only.
        most_mb: u64 = 200,
        /// Kinds read: empty for all.
        kinds: Vec<String> = vec![],
        /// Programs on this computer.
        apps: bool = true,
    }

    Browsers {
        /// By id ("chrome", "safari"). Nothing is read until it is switched on.
        on: Vec<String> = vec![],
        history: bool = true,
        bookmarks: bool = true,
        /// How far back.
        days: u32 = 365,
        /// Also read the text of public pages: "none", "bookmarks" or "often" (bookmarks, and pages visited often).
        read_pages: String = "bookmarks".into(),
        /// Sites never kept, by name: "bank.example" also covers "www.bank.example".
        skip: Vec<String> = vec![],
    }

    AppSource {
        on: bool = false,
        /// How far back, in days. 0: all.
        days: u32 = 0,
        /// Chats, folders or accounts left out, by name.
        skip: Vec<String> = vec![],
        /// Set for this app only (a folder, a profile).
        with: Map<String, Value> = Map::new(),
    }

    Site {
        id: String = String::new(),
        name: String = String::new(),
        on: bool = true,
        /// Where to start.
        start: Vec<String> = vec![],
        /// Pages to keep to, as patterns ("https://docs.example.com/guide/*"). Empty: the sites of all start addresses.
        keep: Vec<String> = vec![],
        skip: Vec<String> = vec![],
        /// Links away from the start, and the most pages.
        depth: u32 = 4,
        pages: u32 = 500,
        /// How often to look for changes, in hours. Pages that change more are looked at more.
        every_hours: u32 = 24,
        /// Pages at once, and the least time between two, in milliseconds.
        at_once: u32 = 4,
        pause_ms: u64 = 250,
        /// Mind robots.txt. Switch it off only for a site of your own.
        robots: bool = true,
        /// "auto" (only where a page is empty without it), "always" or "never" run the page's own code first.
        javascript: String = "auto".into(),
        /// Also keep the pictures in pages.
        pictures: bool = true,
        /// Also keep a picture of each page, to find it by how it looks. This takes the most room and time.
        screenshots: bool = false,
        /// The profile of a Crowler window signed in to this site. Empty: read as a visitor.
        signed_in: String = String::new(),
    }

    Account {
        id: String = String::new(),
        /// "slack", "github", "notion"... : a recipe.
        service: String = String::new(),
        name: String = String::new(),
        on: bool = true,
        every_minutes: u32 = 30,
        days: u32 = 365,
        /// Channels, folders or projects to keep to, and to leave out. Empty: all.
        keep: Vec<String> = vec![],
        skip: Vec<String> = vec![],
        with: Map<String, Value> = Map::new(),
    }

    /// The model that answers questions and labels items.
    Llm {
        on: bool = false,
        /// "ollama", "vllm", "openai", "openrouter" or "other".
        service: String = "ollama".into(),
        base_url: String = "http://127.0.0.1:11434/v1".into(),
        model: String = String::new(),
        /// A smaller one for labels, when wanted.
        label_model: String = String::new(),
        /// Name of the key in the system's keychain.
        key: String = String::new(),
        /// It can look at pictures.
        vision: bool = false,
        temperature: f32 = 0.2,
        /// How much it can read at once, in tokens.
        context: u32 = 8192,
        /// How much it may write.
        answer: u32 = 700,
        /// Minutes after its last answer after which a model on this computer leaves the memory, with Ollama and LM
        /// Studio. 0: as they are set themselves.
        rest_minutes: u32 = 2,
        /// Sent along as they are (for a server's own options).
        extra: Map<String, Value> = Map::new(),
    }

    /// Categories, keywords and one-line summaries.
    Labels {
        /// "meaning" (by Crowler itself), "llm" (by the language model) or "off".
        with: String = "meaning".into(),
        categories: Vec<Category> = default_categories(),
        keywords: bool = true,
        summary: bool = true,
        /// Kinds labelled. Empty: all but messages, apps and folders.
        kinds: Vec<String> = vec![],
    }

    Category {
        name: String = String::new(),
        /// What belongs in it, in a few words.
        about: String = String::new(),
    }

    Ask {
        /// Passages and pictures given with a question.
        passages: usize = 10,
        pictures: usize = 3,
        /// Offer questions that go on from an answer.
        follow_ups: bool = true,
        /// Told to the language model with each question.
        instructions: String = String::new(),
        /// Look on the web as well, once web search is on. Your question then goes to the service that searches it, never
        /// what was found here.
        web: bool = false,
    }

    /// Searching the web. What you look for is sent to the service of your choice when you ask for it, and nothing else.
    Web {
        /// Nothing is sent there before this is on.
        on: bool = false,
        /// The service: "naget" (naget.com), "google", "brave" or "duckduckgo". Of these three Crowler opens the page with the
        /// results, as a browser does, and reads it. They may ask whether you are a person, which you then answer yourself.
        with: String = "naget".into(),
        /// How thoroughly Naget looks: "balanced" also reads the best pages and picks what answers you, "fast" only looks
        /// into its own index.
        depth: String = "balanced".into(),
        /// Pages to find. Brave shows about 20 at once, Google and DuckDuckGo about 10.
        pages: usize = 10,
        /// Name of the key for Naget in the system's keychain. Without one there are a few free searches a day, which all in
        /// your network share.
        key: String = String::new(),
        base_url: String = "https://naget.com/api".into(),
    }

    /// An account at Naget (naget.com), and what Crowler does with it beside searching the web. The key is the one under
    /// "web". Nothing of this is on by itself.
    Naget {
        /// Who signed in, only to show it. Empty: the key was typed in, or there is none.
        account: String = String::new(),
        filter: Sift = Sift::default(),
        /// Web pages about subjects of yours, kept on this computer and searched here, also without the internet.
        topics: Vec<Topic> = vec![],
        /// Their pages are found with everything else. Off: with a search of the web, and where a subject is looked in.
        topics_everywhere: bool = false,
        /// Collections that your other computers have, too. What is in them is encrypted here before it goes to Naget.
        private: Vec<Private> = vec![],
    }

    /// Naget's context filter: of what was found, only the sentences that answer you. For that the passages found go there,
    /// with what you asked.
    Sift {
        /// In the results, once you stop typing.
        results: bool = false,
        /// In answers: the language model reads what is left.
        answers: bool = false,
        /// For AI assistants, which then have less to read.
        assistants: bool = false,
        /// The tabs whose passages may go there. What is not named here may.
        of: BTreeMap<String, bool> = [("mail", false), ("messages", false)].map(|(k, v)| (k.to_string(), v)).into(),
    }

    Topic {
        /// Made from its name and never changed.
        id: String = String::new(),
        name: String = String::new(),
        on: bool = true,
        /// What the pages are about, in the words of a search. Several: one search each.
        about: Vec<String> = vec![],
        /// The most pages.
        pages: usize = 200,
    }

    Private {
        /// What it is called at Naget, which can read this name. It is made by chance and says nothing.
        name: String = String::new(),
        /// What it is called here.
        title: String = String::new(),
        on: bool = true,
        /// The collection whose things this computer puts into it, by its id or path ("work", "@notes", "~/Papers").
        /// Empty: it only fetches what others put there.
        of: String = String::new(),
        /// How often to look for changes, in minutes.
        every_minutes: u32 = 30,
        /// The most it may take at Naget, in MB, where the first GB of an account is free.
        most_mb: u64 = 1000,
    }

    /// AI assistants on this computer that search with Crowler, such as Claude Code and Codex.
    Assistants {
        /// Lets them in. They can search, read and look at what is found, and change nothing.
        on: bool = false,
        /// What they find, by tab ("mail", "messages"). What is not named here is open to them.
        find: BTreeMap<String, bool> = [("mail", false), ("messages", false)].map(|(k, v)| (k.to_string(), v)).into(),
        /// They may also make, change and remove collections, and so have Crowler read more folders in your home folder,
        /// and websites.
        collections: bool = false,
        /// They may also search the web, once web search is on. What they look for goes to the service that searches it.
        web: bool = false,
    }

    /// Finding lines in files, for `crowler grep` and AI assistants.
    Grep {
        /// Remembers which folders have which files, and in a few bytes for each file what it cannot hold, so that the next
        /// search opens only files that changed or may have what is looked for.
        remember: bool = true,
        /// The most that this may take on the disk, in MB. What was not needed for a month goes anyway.
        most_mb: u64 = 300,
        /// Minutes after the last search of an AI assistant after which it leaves the memory.
        rest_minutes: u32 = 10,
    }

    Action {
        name: String = String::new(),
        /// Kinds it is offered for. Empty: all.
        kinds: Vec<String> = vec![],
        /// A command, with {path}, {url}, {title} or {text} in it. Each is passed as one argument, never through a shell.
        run: Vec<String> = vec![],
        /// Or an address to open.
        open: String = String::new(),
        key: String = String::new(),
    }

    /// New versions of Crowler.
    Updates {
        /// Looks for new versions on github.com, fetches them, and puts them in place while nobody uses Crowler. Off:
        /// only when you ask for it.
        automatic: bool = true,
    }

    WebSearch {
        /// Typed first: "g cheap flights".
        key: String = String::new(),
        name: String = String::new(),
        /// With {q} where the words go.
        url: String = String::new(),
    }
}

fn default_categories() -> Vec<Category> {
    [
        ("Money", "invoices, receipts, quotes, bank statements, taxes, insurance, payslips"),
        ("Work", "projects, meetings, plans, reports, clients, presentations"),
        ("Home", "rent, lease, repairs, utilities, furniture, appliances"),
        ("Travel", "flights, tickets, hotels, bookings, itineraries, maps, visas"),
        ("Health", "doctors, prescriptions, test results, vaccines, fitness"),
        ("Family & friends", "birthdays, plans with friends, school, children, pets, personal messages"),
        ("Learning", "courses, papers, books, lecture notes, tutorials"),
        ("Code & tech", "source code, programming, servers, software settings, errors"),
        ("Shopping", "orders, deliveries, products, prices, returns"),
        ("Food", "recipes, restaurants, menus, groceries"),
        ("News & reading", "articles, blog posts, newsletters"),
        ("Accounts", "sign-ups, subscriptions, security alerts, licences, contracts"),
    ]
    .map(|(name, about)| Category { name: name.into(), about: about.into() })
    .into()
}

impl Config {
    /// Reads the file; where there is none, the defaults.
    pub fn load(file: &Path) -> Result<Config> {
        match std::fs::read_to_string(file) {
            Ok(s) => {
                let mut c: Config = serde_json::from_str(&s).with_context(|| format!("{} is not valid", file.display()))?;
                c.name_collections();
                Ok(c)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
        }
    }

    /// Writes only what differs from the defaults, so the file stays short and new defaults reach everyone.
    pub fn save(&self, file: &Path) -> Result<()> {
        let (mine, plain) = (serde_json::to_value(self)?, serde_json::to_value(Config::default())?);
        let short = differs(&mine, &plain).unwrap_or(Value::Object(Map::new()));
        let tmp = file.with_extension("json.new");
        std::fs::write(&tmp, serde_json::to_string_pretty(&short)? + "\n")?;
        std::fs::rename(&tmp, file)?;
        Ok(())
    }

    /// The settings with some of them changed: objects are merged, `null` puts the default back, the rest is replaced.
    pub fn patched(&self, patch: &Value) -> Result<Config> {
        let mut v = serde_json::to_value(self)?;
        merge(&mut v, patch);
        serde_json::from_value(v).context("this setting has the wrong form")
    }
}

impl Assistants {
    /// The tabs whose things no assistant is given.
    pub fn closed(&self) -> Vec<Group> {
        Group::ALL.into_iter().filter(|g| self.find.get(g.id()) == Some(&false)).collect()
    }
}

fn differs(a: &Value, b: &Value) -> Option<Value> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            // a map with an entry removed cannot be told by what differs: keep it whole
            if y.keys().any(|k| !x.contains_key(k)) {
                return Some(a.clone());
            }
            let m: Map<String, Value> = x.iter().filter_map(|(k, v)| y.get(k).map_or(Some(v.clone()), |w| differs(v, w)).map(|v| (k.clone(), v))).collect();
            (!m.is_empty()).then_some(Value::Object(m))
        }
        _ => (a != b).then(|| a.clone()),
    }
}

/// Objects are merged, `null` takes an entry out, the rest is replaced.
pub(crate) fn merge(into: &mut Value, patch: &Value) {
    match (into, patch) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                if v.is_null() {
                    a.remove(k);
                } else {
                    merge(a.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (a, b) => *a = b.clone(),
    }
}

/// "~/x" as a full path. Windows takes "C:/x" too, but the index knows what lies there as "C:\x": so it is written here.
/// (One like "/x" is none of Windows: an app may have handed in what lies so on another computer.)
pub fn expand(path: &str) -> PathBuf {
    let at = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => home().join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(path),
    };
    match at.to_str() {
        Some(p) if cfg!(windows) && at.is_absolute() => Path::new(&p.replace('/', "\\")).components().collect(),
        _ => at,
    }
}

pub fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// The one path to a file or folder that is there, without links. Windows writes it in a form that no program shows and
/// few open ("\\?\C:\x", "\\?\UNC\server\x"): here it is as people know it.
pub fn real(p: &Path) -> Option<PathBuf> {
    let p = p.canonicalize().ok()?;
    let usual = p.to_str().and_then(|s| s.strip_prefix(r"\\?\")).map(|s| s.strip_prefix(r"UNC\").map_or(s.into(), |s| format!(r"\\{s}")));
    Some(usual.map_or(p, PathBuf::from))
}

/// A full path, with the home folder as "~".
pub fn short(path: &str) -> String {
    match path.strip_prefix(home().to_string_lossy().as_ref()) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("~{rest}"),
        _ => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_short_file_keeps_the_other_defaults() {
        let c: Config = serde_json::from_value(json!({"look": {"theme": "dark"}, "someday": 1})).unwrap();
        assert_eq!((c.look.theme.as_str(), c.look.shortcut.as_str()), ("dark", "Alt+Space"));
        assert_eq!(c.ranking, Ranking::default());
    }

    #[test]
    fn writes_only_what_was_changed_and_reads_it_back() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("settings.json");
        let c = Config::default().patched(&json!({"ranking": {"sources": {"slack": 0.5}}, "look": {"accent": "#ff0000"}, "files": {"folders": ["~/Work"]}})).unwrap();
        c.save(&f).unwrap();
        let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(on_disk, json!({"ranking": {"sources": {"slack": 0.5}}, "look": {"accent": "#ff0000"}, "files": {"folders": ["~/Work"]}}));
        assert_eq!(Config::load(&f).unwrap(), c);
        // null puts the default back
        let back = c.patched(&json!({"look": {"accent": null}, "files": {"folders": null}})).unwrap();
        assert_eq!((back.look, back.files), (Look::default(), Files::default()));
    }

    #[test]
    fn a_default_taken_away_stays_away() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("settings.json");
        let mut c = Config::default();
        c.ranking.half_life_days.remove("mail");
        c.save(&f).unwrap();
        assert!(!Config::load(&f).unwrap().ranking.half_life_days.contains_key("mail"));
    }

    #[test]
    fn every_setting_is_explained_by_its_comment() {
        let of = |g: &str, n: &str| EXPLAINED.iter().find(|x| x.0 == g).and_then(|x| x.2.iter().find(|f| f.0 == n)).copied().unwrap();
        assert_eq!(of("Look", "shortcut").2.trim(), "Opens Crowler from anywhere.");
        assert_eq!(of("Look", "scale").1, "f32");
        assert_eq!(EXPLAINED[0].0, "Config");
    }

    #[test]
    fn refuses_a_wrong_form() {
        assert!(Config::default().patched(&json!({"look": {"scale": "big"}})).is_err());
    }

    #[test]
    fn home_folder_both_ways() {
        let p = expand("~/Documents/a.pdf");
        assert!(p.is_absolute() && short(&p.to_string_lossy()).replace('\\', "/") == "~/Documents/a.pdf");
        assert_eq!(expand("/tmp/~x"), PathBuf::from("/tmp/~x"));
        assert_eq!(expand("C:/Users/ada/Tax papers/").to_string_lossy(), if cfg!(windows) { r"C:\Users\ada\Tax papers" } else { "C:/Users/ada/Tax papers/" });
        assert_eq!(expand("//nas/scans/2025").to_string_lossy(), if cfg!(windows) { r"\\nas\scans\2025" } else { "//nas/scans/2025" });
        assert_eq!(expand("/harbour/ada").to_string_lossy(), "/harbour/ada");
    }
}
