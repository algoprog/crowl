/** What the engine says, and what the windows ask of the app. */

export type Group = 'files' | 'pictures' | 'messages' | 'mail' | 'web' | 'notes' | 'sessions' | 'people' | 'apps'
export type Kind =
  | 'file' | 'document' | 'sheet' | 'slides' | 'code' | 'image' | 'video' | 'audio' | 'page' | 'bookmark'
  | 'mail' | 'message' | 'note' | 'event' | 'task' | 'contact' | 'app' | 'folder' | 'post' | 'session'

export interface Item {
  id: number
  source: string
  ext: string
  kind: Kind
  title: string
  /** What opens it: a path or an address. */
  open: string
  place: string
  author: string
  people: string[]
  created: number | null
  modified: number | null
  added: number
  mime: string
  size: number
  uses: number
  used: number | null
  opens: number
  opened: number | null
  starred: boolean
  pinned: boolean
  category: string
  keywords: string[]
  summary: string
  extra: Record<string, unknown>
}

export type Why =
  | { why: 'title' | 'pinned' | 'starred' | 'source' }
  | { why: 'text' | 'told'; words: string[] }
  | { why: 'guess'; word: string }
  | { why: 'meaning' | 'looks'; how: number }
  | { why: 'used'; times: number; last: number | null }
  | { why: 'new'; at: number }
  | { why: 'picked'; times: number }
  | { why: 'fits'; what: string }

export interface Hit {
  item: Item
  group: Group
  source_name: string
  /** Pieces of the title and of the text: every second one is a match. */
  title: string[]
  text: string[]
  chunk: number
  ord: number
  place: string
  picture: boolean
  date: number
  score: number
  why: Why[]
  /** The same thing found elsewhere too: item number and where. */
  also: [number, string][]
  /** The collections it is in, by id. */
  collections?: string[]
}

export interface Filter {
  groups?: Group[]
  kinds?: Kind[]
  sources?: string[]
  exts?: string[]
  people?: string[]
  places?: string[]
  categories?: string[]
  /** By id, and folders by their paths. None: everything, but for what is kept apart. */
  collections?: string[]
  after?: number | null
  before?: number | null
  pinned?: boolean
  /** Only what has a picture: photos, pages that were looked at, pictures in web pages. */
  looks?: boolean
}

export interface Request {
  text: string
  filter?: Filter
  limit?: number
  typing?: boolean
  only?: number[]
  /** A picture handed in before (`/v1/look`). */
  picture?: string
  /** The same as before, because something new came in: indexing does not wait for it. */
  again?: boolean
}

export interface Remark { said: string; kind: string; from: number | null; to: number | null }
export interface Answer {
  results: Hit[]
  groups: [Group, number][]
  sources: [string, number][]
  understood: { filter: Filter; remarks: Remark[]; guessed: [string, string][]; asks: boolean }
  /** Milliseconds for words, meaning (below zero: the model was not ready) and ordering. */
  took: [number, number, number]
}

export interface Chunk { id: number; ord: number; place: string; text: string; picture: boolean; page: boolean }
export interface Whole { item: Item; group: Group; source_name: string; chunks: Chunk[]; details: Detail[] }

/** What is worth knowing at a glance of what a page is about, as the page itself says it: `extra.facts` of an item. */
export interface Glance {
  is: string
  /** How it is rated, what would be best, and by how many. */
  rating?: number; best?: number; ratings?: number
  price?: number; price_to?: number; was?: number; currency?: string
  /** "InStock", "SoldOut" … */
  stock?: string
  /** As the page says them: "2027-01-21T18:30:00+00:00" is the time there. */
  starts?: string; ends?: string; until?: string
  status?: string; where?: string; by?: string; pay?: string
  minutes?: number
}
/** Something that a page says it is about or has on it: a product, a recipe, a place, a list. The first one is what it is about. */
export interface Detail {
  type: string
  name: string
  url?: string
  about?: string
  facts: Partial<Glance>
  rows: { name: string; values: string[] }[]
  reviews?: { by?: string; at?: string; rating?: number; best?: number; title?: string; text?: string }[]
  questions?: { asked: string; answers: string[] }[]
  items?: { name: string; note: string; url: string }[]
}

export interface Cited { n: number; item: Item; group: Group; source_name: string; place: string[]; chunk: number; picture: boolean }

/** Who can search the web for Crowler. */
export type Searcher = 'naget' | 'google' | 'brave' | 'duckduckgo'
/** A page of the web, as one of them found it. `shown`: where it is, when `url` leads there over the service's own site. */
export interface WebPage {
  title: string
  url: string
  shown?: string
  /** "docs.example.com" */
  site: string
  /** What it says about what was looked for, in Markdown. */
  text: string
  /** The day it was published, where that is known: "2026-03-14". */
  date: string | null
  /** It is kept on this computer, under this number. */
  item?: number
}
/** `took` in milliseconds; 0: the same was asked just before. `note`: why these are only pages that are kept here, or none.
 * `open`: where a browser shows what was looked for, when Crowler could not read it there. */
export interface WebSeen { pages: WebPage[]; took: number; credits: string; note: string; open?: string }
/** A page that an answer may rest on. */
export interface CitedPage { n: number; web: WebPage }

export type Access = { state: 'absent' | 'ready' } | { state: 'needs'; what: string; how: string; settings: string | null }
export type Sort = 'files' | 'browser' | 'pages' | 'app' | 'session' | 'site' | 'account' | 'topic' | 'private' | 'own'
export interface Source {
  id: string
  name: string
  about: string
  sort: Sort
  on: boolean
  access: Access
  items: number
  reading: boolean
  done: number
  all: number
  read_at: number | null
  due: number | null
  error: string
  warnings: string[]
  skipped: number
  /** A download that was interrupted, and can go on. */
  unfinished?: boolean
}

/** Another app on this computer that has Crowler search its own things. */
export interface Guest { id: string; name: string; on: boolean; added: number; used: number; items: number; learning: boolean; size: number }

export interface Fetching { running: boolean; done: number; all: number; file: string; error: string }
export interface Status {
  items: number
  kinds: Partial<Record<Kind, number>>
  passages: number
  /** Passages found by what they mean too. */
  learned: number
  waiting: { vectors: number; words: number; pictures: number }
  reading: boolean
  hold: 'ending' | 'paused' | 'battery' | null
  /** What search by meaning needs. Crowler fetches it by itself. */
  model: { state: 'off' | 'missing' | 'resting' | 'loading' | 'ready' | 'failed'; error: string; download: Fetching }
  size: { texts: number; words: number; vectors: number; pictures: number }
  settings_file: string
  app: boolean
}

/** An AI assistant on this computer. `other`: what it has for Crowler starts something else. */
export interface Assistant { id: string; name: string; /** Its settings. */ file: string; state: 'connected' | 'ready' | 'other' | 'unreadable'; error: string }
export interface Assistants {
  here: Assistant[]
  /** What one starts to talk with Crowler. */
  start: { command: string; args: string[] }
  /** The last things they asked for, the newest first. */
  asked: { at: number; who: string; tool: string; what: string; found: number | null }[]
}

/** How it stands with new versions of Crowler. */
export interface Update {
  /** The version that runs. */
  version: string
  /** Why this Crowler cannot update itself; empty when it can. */
  stuck: string
  new: { version: string; notes: string; size: number } | null
  looking: boolean
  /** When it last heard which version is the newest; 0: not yet. */
  looked_at: number
  error: string
  /** Versions are not open to everyone: it needs a key to look. */
  closed: boolean
  download: Fetching
  /** The new version waits to take the place of this one. */
  ready: boolean
  /** The system will ask for a password. */
  asks: boolean
  /** It goes in by itself, while nobody uses Crowler. */
  alone: boolean
  /** How the last update went. */
  outcome: { from: string; to: string; at: number; error: string } | null
}

export interface Look {
  theme: 'system' | 'dark' | 'light'
  accent: string
  rows: 'roomy' | 'tight'
  scale: number
  position: 'top' | 'center'
  preview: boolean
  shortcut: string
  wall_shortcut: string
  keys: Record<string, string>
  tabs: string[]
  /** Folders with at least so many things in them are offered like collections. 0: none. */
  folders_from: number
  /** Whether the collections that are there by themselves are offered, and those of them that are not. */
  automatic: boolean
  automatic_off: string[]
  css: string
  start_at_login: boolean
  in_dock: boolean
  close_on_blur: boolean
  start_with: 'recent' | 'used' | 'nothing'
  remember_seconds: number
}
export interface Llm { on: boolean; service: string; base_url: string; model: string; label_model: string; key: string; vision: boolean; temperature: number; context: number; answer: number; extra: Record<string, unknown> }
export interface AppSource { on: boolean; days: number; skip: string[]; with: Record<string, unknown> }
export interface Site { id: string; name: string; on: boolean; start: string[]; keep: string[]; skip: string[]; depth: number; pages: number; every_hours: number; at_once: number; pause_ms: number; robots: boolean; javascript: string; pictures: boolean; screenshots: boolean; signed_in: string }
/** A part of all that is kept, with places and settings of its own. */
export interface Collection {
  id: string
  name: string
  about: string
  /** The one that it is a part of, by id: who looks in that one looks in this one too. "": none. */
  part_of: string
  folders: string[]
  skip: string[]
  only: string[]
  /** Whole sources, by id: "slack:work", "web:handbook". */
  sources: string[]
  /** Found only when it is looked in. */
  apart: boolean
  assistants: boolean
  /** What it has otherwise than the rest. */
  settings: {
    files?: { hidden?: boolean; gitignore?: boolean; kinds?: string[]; most_mb?: number }
    indexing?: { read_pictures?: boolean; learn?: Record<string, boolean> } & Record<string, unknown>
    ranking?: Record<string, unknown>
  }
}
/** The same with what is in it and in its parts now, and those of its folders that are not there. */
export interface Collected extends Collection { items: number; kinds: Partial<Record<Kind, number>>; reading: boolean; missing: string[] }
/** Each folder can be looked in like a collection, by its path. `more`: there are such folders in it, too. */
export interface Folder { path: string; items: number; more: boolean }
/** A collection that is there by itself, one for each sort of thing, or a part of one: an app or account, a place in it, a
 * folder. `under`: the names on the way to it, where it was looked for by its own. `more`: it has parts. */
export interface Offer { id: string; name: string; path?: string; under?: string; what: 'sort' | 'source' | 'place' | 'folder'; source?: string; items: number; more: boolean }
export interface Account { id: string; service: string; name: string; on: boolean; every_minutes: number; days: number; keep: string[]; skip: string[]; with: Record<string, unknown> }
export interface Action { name: string; kinds: Kind[]; run: string[]; open: string; key: string }
export interface WebSearch { key: string; name: string; url: string }
export interface Category { name: string; about: string }
export interface Config {
  look: Look
  ranking: Record<string, unknown> & { sources: Record<string, number>; kinds: Record<string, number>; half_life_days: Record<string, number> }
  /** `learn`: by kind, whether it is also learned by what it means; "data" is logs and tables. What is not named is. */
  indexing: Record<string, unknown> & { learn: Record<string, boolean>; read_pictures: boolean; pages_as_pictures: string; video_pictures: number; speed: string; pause_on_battery: boolean }
  meaning: Record<string, unknown> & { with: string; api: Record<string, unknown>; about: Record<string, boolean> }
  files: { on: boolean; folders: string[]; skip: string[]; gitignore: boolean; hidden: boolean; most_mb: number; kinds: string[]; apps: boolean }
  browsers: { on: string[]; history: boolean; bookmarks: boolean; days: number; read_pages: string; skip: string[] }
  apps: Record<string, AppSource>
  sites: Site[]
  accounts: Account[]
  collections: Collection[]
  llm: Llm
  labels: { with: string; categories: Category[]; keywords: boolean; summary: boolean; kinds: string[] }
  /** `web`: answers look on the web as well. */
  ask: { passages: number; pictures: number; follow_ups: boolean; instructions: string; web: boolean }
  /** Searching the web. `with`: who does it. The rest is for Naget: `depth` is "balanced" or "fast", `key` its name in the
   * keychain. */
  web: { on: boolean; with: Searcher; depth: string; pages: number; key: string; base_url: string }
  /** The account at Naget and what is done with it. `account`: who signed in. `topics_everywhere`: pages kept for a subject
   * are found with all else. */
  naget: { account: string; filter: Sift; topics: Topic[]; topics_everywhere: boolean; private: Private[] }
  actions: Action[]
  web_searches: WebSearch[]
  /** `find`: by tab, whether they may have what is in it. What is not named is open to them. `collections`: they may make,
   * change and remove collections. `web`: they may search the web, too. */
  assistants: { on: boolean; find: Record<string, boolean>; collections: boolean; web: boolean }
  updates: { automatic: boolean }
}
/** Where Naget's context filter leaves only what answers. `of`: by tab, whether passages may go there; what is not named may. */
export interface Sift { results: boolean; answers: boolean; assistants: boolean; of: Record<string, boolean> }
/** Pages of the web about a subject, kept on this computer. */
export interface Topic { id: string; name: string; on: boolean; about: string[]; pages: number }
/** A collection that other computers have too. `name`: at Naget; `of`: what this computer puts into it, by the id or path of
 * a collection; `most_mb`: the most it may take there. */
export interface Private { name: string; title: string; on: boolean; of: string; every_minutes: number; most_mb: number }
/** How it stands. `own`: the things in it from here; `bytes`: at Naget; `at`: when it was last the same here and there. */
export interface Synced extends Pick<Private, 'name' | 'title' | 'on' | 'of'> { own: number; bytes: number; at: number | null }
/** What Naget says of the account. Without a key it is not asked. `free`: of `credits`, those that end today; `granted`: those that stay. */
export interface AtNaget { key: boolean; name?: string; unlimited?: boolean; credits?: number; free?: number; granted?: number; reset_at?: string; error?: string }
/** Pages about a subject that could be fetched, and what they cost. */
export interface Pages { pages: number; credits: number }
/** Of a result, the sentences that answer what was typed, and the passage that each stands in. None: nothing in it does. */
export interface Sifted { item: number; bits: Bit[] }
export interface Bit { ord: number; place: string; text: string }

/** A part of a settings change: objects are merged, `null` puts the default back. */
export type Patch<T> = { [K in keyof T]?: (T[K] extends unknown[] ? T[K] : T[K] extends object ? Patch<T[K]> : T[K]) | null }

/** What the app tells its windows. */
export type Told =
  | { what: 'status'; value: Status }
  | { what: 'settings'; value: Config }
  | { what: 'update'; value: Update }
  | { what: 'settings-error' | 'trouble'; value: string | null }
  | { what: 'index'; value: unknown }
  /** An assistant asked for something. */
  | { what: 'assistants'; value: null }
  /** The window was opened. `again`: soon after it was closed, so what was typed is still wanted. */
  | { what: 'shown'; value: { wall: boolean; again: boolean } }
  | { what: 'hidden'; value: null }
  | { what: 'engine'; value: { ready: boolean; error: string } }
  /** Settings should show this part. */
  | { what: 'go'; value: string }
  | { what: 'signing-in'; value: SigningIn }

/** What stands over a page of a service, which the user signs in with or which has a question for them. */
export interface SigningIn {
  name: string
  address: string
  /** Who ends it: the window closes itself once somebody is signed in, or the question is answered, or the user says so. */
  by: 'itself' | 'answer' | 'user'
  state: 'open' | 'done'
  /** Something to tell, instead of what to do. */
  said: string
}

export type OpenHow = 'open' | 'folder' | 'look' | 'with'

/** What the windows can ask of the app itself. */
export interface Bridge {
  hide(): void
  /** How much of the screen the search window takes. */
  size(as: 'bar' | 'full' | 'wall'): void
  /** Opens an item, or shows it where it is. Gives back what went wrong, for people. */
  open(id: number, how: OpenHow, words: string): string
  openAddress(url: string): void
  copy(text: string): void
  /** Copies where a link leads, when it goes over the site of a search service. */
  copyAddress(url: string): void
  copyPicture(id: number, chunk: number): string
  act(id: number, action: number, words: string): string
  drag(id: number): void
  settings(part?: string): void
  /** Lets the user choose folders. */
  folders(): string[]
  archives(): string[]
  systemSettings(address: string): void
  /** Opens a window to sign in with. `id`: the account it is for, when it is there already. */
  signIn(service: string, id?: string): { id: string; name: string } | null
  /** Connects with what was typed: a key, or an address and a password. */
  connect(service: string, typed: Typed, id?: string): { id: string; name: string }
  signSite(url: string): string | null
  /** The same for Naget: Crowler then makes a key of its own there. False: the window was closed before that. */
  signInNaget(): boolean
  /** From the bar over a page to sign in with. */
  signingIn(how: 'done' | 'cancel'): void
  services(): Service[]
  openSettingsFile(): void
  showData(): void
  /** Shows the licences of Crowler and of all the work of others in it. */
  licences(): void
  relaunch(): void
  /** Ends Crowler, puts the new version in place, and opens it. */
  renew(): void
  quit(): void
  shortcutWorks(keys: string): boolean
  /** Keys are being chosen: the app's own do nothing meanwhile. */
  record(on: boolean): void
  /** Opens the search window. */
  search(): void
  /** `news`: this version is new here, and nobody has looked yet at what changed. */
  about(): { version: string; electron: string; platform: string; packaged: boolean; news: boolean }
  /** What changed was looked at. */
  seen(): void
  /** The first steps are done. */
  welcomed(): void
}
/** An online service Crowler can read. */
export interface Service {
  id: string
  name: string
  about: string
  /** What stands for it until its own icon is known. */
  colour: string
  /** What the user types to connect it. Empty: it is signed in to in a window of its own. */
  fields: { id: keyof Typed; label: string; hint?: string; hidden?: boolean; optional?: boolean }[]
  /** How to get what is typed, and the page where. */
  steps?: string[]
  link?: string
  /** Its terms let no program read an account. */
  forbids?: boolean
}
export interface Typed { address?: string; secret?: string; server?: string }

export type Asked = { [K in keyof Bridge]: (...a: Parameters<Bridge[K]>) => Promise<ReturnType<Bridge[K]>> }
