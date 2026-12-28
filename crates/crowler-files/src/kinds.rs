//! What a file is: by its name, then by how it begins, since names lie.

use std::collections::HashMap;
use std::sync::OnceLock;

use crowler_core::Kind;

/// How a file is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// Plain text; `lang` for source code and data files.
    Text(&'static str),
    Markdown,
    Html,
    Csv,
    Subtitles,
    Notebook,
    Calendar,
    Contacts,
    Rtf,
    Pdf,
    Docx,
    Pptx,
    Xlsx,
    Xlsb,
    Xls,
    Doc,
    Ppt,
    Odt,
    Odp,
    Ods,
    Epub,
    /// Pages, Numbers and Keynote.
    Iwork,
    Mail,
    OutlookMail,
    Mailbox,
    Zip,
    Tar,
    TarGz,
    Picture,
    Svg,
    Sound,
    Video,
    Djvu,
    /// Found by name; what is in it is not read.
    Name,
}

impl Form {
    /// Read by parsers large enough to be kept apart from the app.
    pub fn apart(self) -> bool {
        use Form::*;
        match self {
            Text(_) | Markdown | Csv | Subtitles | Calendar | Contacts | Svg | Name => false,
            Picture => crate::picture::APART,
            _ => true,
        }
    }
    /// Only its first and last kilobytes are read, so its size does not matter.
    pub fn only_tags(self) -> bool {
        matches!(self, Form::Sound | Form::Video)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Type {
    pub form: Form,
    pub kind: Kind,
    pub mime: &'static str,
}

const fn t(form: Form, kind: Kind, mime: &'static str) -> Type {
    Type { form, kind, mime }
}

/// Extensions, with what they mean.
const TABLE: &[(&str, Type)] = &[
    ("txt text log out err nfo readme", t(Form::Text(""), Kind::Document, "text/plain")),
    ("md markdown mdown mkd mdx rmd qmd", t(Form::Markdown, Kind::Document, "text/markdown")),
    ("rst adoc asciidoc org textile wiki", t(Form::Text(""), Kind::Document, "text/plain")),
    ("tex ltx latex sty cls bib", t(Form::Text("LaTeX"), Kind::Document, "text/x-tex")),
    ("html htm xhtml xht shtml", t(Form::Html, Kind::Document, "text/html")),
    ("srt vtt sbv", t(Form::Subtitles, Kind::Document, "text/vtt")),
    ("ass ssa lrc", t(Form::Text(""), Kind::Document, "text/plain")),
    ("rtf", t(Form::Rtf, Kind::Document, "application/rtf")),
    ("pdf ai", t(Form::Pdf, Kind::Document, "application/pdf")),
    ("djvu djv", t(Form::Djvu, Kind::Document, "image/vnd.djvu")),
    ("docx docm dotx dotm", t(Form::Docx, Kind::Document, "application/vnd.openxmlformats-officedocument.wordprocessingml.document")),
    ("doc dot", t(Form::Doc, Kind::Document, "application/msword")),
    ("odt ott", t(Form::Odt, Kind::Document, "application/vnd.oasis.opendocument.text")),
    ("pages", t(Form::Iwork, Kind::Document, "application/vnd.apple.pages")),
    ("epub", t(Form::Epub, Kind::Document, "application/epub+zip")),
    ("pptx pptm ppsx ppsm potx potm", t(Form::Pptx, Kind::Slides, "application/vnd.openxmlformats-officedocument.presentationml.presentation")),
    ("ppt pps pot", t(Form::Ppt, Kind::Slides, "application/vnd.ms-powerpoint")),
    ("odp otp", t(Form::Odp, Kind::Slides, "application/vnd.oasis.opendocument.presentation")),
    ("key", t(Form::Iwork, Kind::Slides, "application/vnd.apple.keynote")),
    ("xlsx xlsm xltx xltm xlam", t(Form::Xlsx, Kind::Sheet, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")),
    ("xlsb", t(Form::Xlsb, Kind::Sheet, "application/vnd.ms-excel.sheet.binary.macroenabled.12")),
    ("xls xlt xla", t(Form::Xls, Kind::Sheet, "application/vnd.ms-excel")),
    ("ods ots", t(Form::Ods, Kind::Sheet, "application/vnd.oasis.opendocument.spreadsheet")),
    ("numbers", t(Form::Iwork, Kind::Sheet, "application/vnd.apple.numbers")),
    ("csv tsv tab psv", t(Form::Csv, Kind::Sheet, "text/csv")),
    ("ipynb", t(Form::Notebook, Kind::Code, "application/x-ipynb+json")),
    ("eml emlx", t(Form::Mail, Kind::Mail, "message/rfc822")),
    ("msg oft", t(Form::OutlookMail, Kind::Mail, "application/vnd.ms-outlook")),
    // web pages saved as one file: the same form as a mail
    ("mht mhtml", t(Form::Mail, Kind::Document, "multipart/related")),
    ("mbox mbx", t(Form::Mailbox, Kind::Mail, "application/mbox")),
    ("ics ical ifb icalendar", t(Form::Calendar, Kind::Event, "text/calendar")),
    ("vcf vcard", t(Form::Contacts, Kind::Contact, "text/vcard")),
    ("zip jar war apk ipa xpi crx whl nupkg aar cbz", t(Form::Zip, Kind::File, "application/zip")),
    ("tar", t(Form::Tar, Kind::File, "application/x-tar")),
    ("tgz tar.gz", t(Form::TarGz, Kind::File, "application/gzip")),
    ("gz bz2 xz zst 7z rar lz lzma tbz txz tar.bz2 tar.xz tar.zst dmg iso pkg deb rpm msi exe dll so dylib bin dat db sqlite sqlite3 class o a pyc wasm ttf otf woff woff2 parquet arrow npy npz h5 hdf5 pt pth onnx gguf safetensors pkl blend fbx glb stl step dwg psb indd qxd sketch fig xd cbr mobi azw azw3 xps one wpd wps vsd vsdx mdb accdb pst ost torrent swp lock idx pack p12 pfx keychain", t(Form::Name, Kind::File, "application/octet-stream")),
    ("jpg jpeg jpe jfif", t(Form::Picture, Kind::Image, "image/jpeg")),
    ("png apng", t(Form::Picture, Kind::Image, "image/png")),
    ("gif", t(Form::Picture, Kind::Image, "image/gif")),
    ("webp", t(Form::Picture, Kind::Image, "image/webp")),
    ("heic heif hif", t(Form::Picture, Kind::Image, "image/heic")),
    ("avif", t(Form::Picture, Kind::Image, "image/avif")),
    ("tif tiff", t(Form::Picture, Kind::Image, "image/tiff")),
    ("bmp dib", t(Form::Picture, Kind::Image, "image/bmp")),
    ("ico icns cur", t(Form::Picture, Kind::Image, "image/x-icon")),
    ("jp2 j2k jxl tga exr hdr pbm pgm ppm pnm psd", t(Form::Picture, Kind::Image, "image/x-other")),
    ("dng cr2 cr3 crw nef nrw arw srf sr2 raf orf rw2 pef srw raw rwl 3fr iiq", t(Form::Picture, Kind::Image, "image/x-raw")),
    ("svg", t(Form::Svg, Kind::Image, "image/svg+xml")),
    ("mp3", t(Form::Sound, Kind::Audio, "audio/mpeg")),
    ("m4a m4b aac", t(Form::Sound, Kind::Audio, "audio/mp4")),
    ("wav", t(Form::Sound, Kind::Audio, "audio/wav")),
    ("flac", t(Form::Sound, Kind::Audio, "audio/flac")),
    ("ogg oga opus spx", t(Form::Sound, Kind::Audio, "audio/ogg")),
    ("aif aiff aifc", t(Form::Sound, Kind::Audio, "audio/aiff")),
    ("ape mpc wv", t(Form::Sound, Kind::Audio, "audio/x-other")),
    ("wma caf amr mid midi", t(Form::Name, Kind::Audio, "audio/x-other")),
    ("mp4 m4v", t(Form::Video, Kind::Video, "video/mp4")),
    ("mov qt", t(Form::Video, Kind::Video, "video/quicktime")),
    ("3gp 3g2", t(Form::Video, Kind::Video, "video/3gpp")),
    ("mkv", t(Form::Video, Kind::Video, "video/x-matroska")),
    ("webm", t(Form::Video, Kind::Video, "video/webm")),
    ("avi", t(Form::Video, Kind::Video, "video/x-msvideo")),
    ("wmv mpg mpeg flv vob ogv mts m2ts", t(Form::Video, Kind::Video, "video/x-other")),
    // ".ts" is TypeScript far more often than a television recording
    ("json jsonc json5 geojson jsonl ndjson webmanifest har", t(Form::Text("JSON"), Kind::Code, "application/json")),
    ("yaml yml", t(Form::Text("YAML"), Kind::Code, "application/yaml")),
    ("toml", t(Form::Text("TOML"), Kind::Code, "application/toml")),
    ("xml xsd xsl xslt plist rss atom opml kml gpx xaml wsdl", t(Form::Text("XML"), Kind::Code, "application/xml")),
    ("ini cfg conf config properties env editorconfig desktop service reg inf gitconfig", t(Form::Text("Settings"), Kind::Code, "text/plain")),
];

/// Source code: extension, language.
const CODE: &[(&str, &str)] = &[
    ("rs", "Rust"), ("py pyw pyi pyx", "Python"), ("js mjs cjs jsx", "JavaScript"), ("ts tsx mts cts", "TypeScript"),
    ("c h", "C"), ("cc cpp cxx c++ hpp hh hxx ino", "C++"), ("cu cuh", "CUDA"), ("cs csx", "C#"), ("java", "Java"),
    ("kt kts", "Kotlin"), ("swift", "Swift"), ("m mm", "Objective-C"), ("go", "Go"), ("rb erb rake gemspec", "Ruby"), ("php phtml", "PHP"),
    ("scala sc sbt", "Scala"), ("clj cljs cljc edn", "Clojure"), ("ex exs", "Elixir"), ("erl hrl", "Erlang"), ("hs lhs", "Haskell"),
    ("ml mli", "OCaml"), ("fs fsx fsi", "F#"), ("lua", "Lua"), ("pl pm t", "Perl"), ("r", "R"), ("jl", "Julia"), ("dart", "Dart"),
    ("zig", "Zig"), ("nim", "Nim"), ("d", "D"), ("v sv vh svh", "Verilog"), ("vhd vhdl", "VHDL"), ("asm s", "Assembly"), ("f f90 f95 f03 for", "Fortran"),
    ("cob cbl", "COBOL"), ("pas pp dpr", "Pascal"), ("vb vbs bas", "Visual Basic"), ("ps1 psm1 psd1", "PowerShell"), ("bat cmd", "Batch"),
    ("sh bash zsh fish ksh command", "Shell"), ("sql ddl dml", "SQL"), ("css scss sass less styl", "CSS"), ("vue", "Vue"), ("svelte", "Svelte"), ("astro", "Astro"),
    ("graphql gql", "GraphQL"), ("proto", "Protocol Buffers"), ("thrift", "Thrift"), ("tf tfvars hcl", "Terraform"), ("cmake", "CMake"), ("mk mak", "Make"),
    ("gradle groovy", "Groovy"), ("dockerfile", "Docker"), ("nix", "Nix"), ("lean", "Lean"), ("agda", "Agda"), ("idr", "Idris"),
    ("el lisp lsp scm ss rkt", "Lisp"), ("tcl", "Tcl"), ("awk", "Awk"), ("sed", "Sed"), ("diff patch", "Diff"), ("applescript scpt", "AppleScript"),
    ("sol", "Solidity"), ("wat", "WebAssembly"), ("glsl vert frag wgsl hlsl metal", "Shader"), ("gd", "GDScript"), ("pug jade", "Pug"), ("hbs mustache ejs njk liquid", "Template"),
    ("stan", "Stan"), ("do ado", "Stata"), ("sas", "SAS"), ("matlab", "MATLAB"), ("vim", "Vim script"), ("ahk", "AutoHotkey"),
];

/// Whole names that say what a file is.
const NAMES: &[(&str, &str)] = &[
    ("dockerfile containerfile", "Docker"), ("makefile gnumakefile", "Make"), ("cmakelists.txt", "CMake"), ("rakefile gemfile", "Ruby"),
    ("jenkinsfile", "Groovy"), ("vagrantfile", "Ruby"), ("justfile", "Make"), ("brewfile", "Ruby"), ("procfile", "Settings"),
    (".gitignore .dockerignore .npmignore .gitattributes .npmrc .editorconfig .env", "Settings"), (".bashrc .zshrc .profile .bash_profile .zprofile", "Shell"),
];

fn table() -> &'static HashMap<&'static str, Type> {
    static T: OnceLock<HashMap<&'static str, Type>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::new();
        for (exts, lang) in CODE {
            m.extend(exts.split(' ').map(|e| (e, t(Form::Text(lang), Kind::Code, "text/x-source"))));
        }
        for (exts, ty) in TABLE {
            m.extend(exts.split(' ').map(|e| (e, *ty)));
        }
        m
    })
}

pub(crate) const UNKNOWN: Type = t(Form::Name, Kind::File, "application/octet-stream");

/// What the name says. None: nothing known.
pub(crate) fn by_name(name: &str) -> Option<Type> {
    let low = name.to_lowercase();
    if let Some((_, lang)) = NAMES.iter().find(|(names, _)| names.split(' ').any(|n| n == low)) {
        return Some(t(Form::Text(lang), Kind::Code, "text/x-source"));
    }
    let mut dots = low.rmatch_indices('.').map(|(i, _)| i);
    let last = dots.next().filter(|&i| i + 1 < low.len() && i > 0);
    // ".tar.gz" before ".gz"
    let two = dots.next().and_then(|i| table().get(&low[i + 1..]));
    match last {
        Some(i) => two.or_else(|| table().get(&low[i + 1..])).copied(),
        None => matches!(low.as_str(), "readme" | "license" | "licence" | "copying" | "changelog" | "authors" | "notice" | "todo" | "contributing").then(|| t(Form::Text(""), Kind::Document, "text/plain")),
    }
}

/// The kind a file has by its name, without opening it.
pub fn kind_of(name: &str) -> Kind {
    by_name(name).map_or(Kind::File, |t| t.kind)
}

/// What a type given beside the bytes says (mail attachments, downloads), when the name says nothing.
pub(crate) fn by_mime(mime: &str) -> Option<Type> {
    let m = mime.split(';').next().unwrap_or("").trim().to_lowercase();
    let other = match m.as_str() {
        "image/jpg" | "image/pjpeg" => "jpg",
        "image/heif" => "heic",
        "image/x-djvu" | "image/djvu" | "application/djvu" | "application/x-djvu" => "djvu",
        "text/xml" | "application/xhtml+xml" => "xml",
        "text/json" => "json",
        "text/rtf" => "rtf",
        "application/x-zip-compressed" => "zip",
        "audio/mp3" => "mp3",
        "audio/x-wav" | "audio/wave" => "wav",
        "audio/x-m4a" => "m4a",
        "application/csv" => "csv",
        "text/x-vcard" => "vcf",
        _ => "",
    };
    if !other.is_empty() {
        return table().get(other).copied();
    }
    if m == "application/octet-stream" || m.ends_with("x-other") || m == "text/x-source" {
        return None;
    }
    TABLE.iter().map(|(_, t)| *t).find(|t| t.mime == m).or_else(|| m.starts_with("text/").then(|| t(Form::Text(""), Kind::Document, "text/plain")))
}

fn ext(e: &str) -> Type {
    table().get(e).copied().unwrap_or(UNKNOWN)
}

/// What the first bytes say. None: they say nothing sure.
pub(crate) fn by_head(h: &[u8]) -> Option<Type> {
    let at = |i: usize, m: &[u8]| h.get(i..i + m.len()) == Some(m);
    let brand = h.get(8..12).unwrap_or(b"");
    Some(match () {
        _ if at(0, b"%PDF-") => ext("pdf"),
        _ if at(0, b"AT&TFORM") => ext("djvu"),
        _ if at(0, b"PK\x03\x04") || at(0, b"PK\x05\x06") => ext("zip"),
        _ if at(0, &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) => ext("doc"),
        _ if at(0, b"{\\rtf") => ext("rtf"),
        _ if at(0, &[0xFF, 0xD8, 0xFF]) => ext("jpg"),
        _ if at(0, b"\x89PNG\r\n\x1a\n") => ext("png"),
        _ if at(0, b"GIF8") => ext("gif"),
        _ if at(0, b"RIFF") && brand == b"WEBP" => ext("webp"),
        _ if at(0, b"RIFF") && brand == b"WAVE" => ext("wav"),
        _ if at(0, b"RIFF") && brand == b"AVI " => ext("avi"),
        _ if at(0, b"II*\0") || at(0, b"MM\0*") => ext("tif"),
        _ if at(4, b"ftyp") => match brand {
            b"heic" | b"heix" | b"hevc" | b"mif1" | b"msf1" | b"heim" | b"heis" => ext("heic"),
            b"avif" | b"avis" => ext("avif"),
            b"crx " => ext("cr3"),
            b"M4A " | b"M4B " => ext("m4a"),
            b"qt  " => ext("mov"),
            _ => ext("mp4"),
        },
        _ if at(0, b"ID3") => ext("mp3"),
        _ if at(0, b"fLaC") => ext("flac"),
        _ if at(0, b"OggS") => ext("ogg"),
        _ if at(0, &[0x1A, 0x45, 0xDF, 0xA3]) => ext("mkv"),
        _ if at(0, &[0x1F, 0x8B]) => ext("gz"),
        _ if at(257, b"ustar") => ext("tar"),
        _ => return None,
    })
}

/// Name and first bytes together. The name wins where both can be true (a DOCX is a ZIP, a CR2 is a TIFF).
pub(crate) fn settle(name: &str, mime: &str, head: &[u8]) -> Type {
    let named = by_name(name).or_else(|| by_mime(mime));
    let Some(seen) = by_head(head) else {
        return match named {
            // its name says a format that always begins with a mark, and the mark is not there
            Some(t) if needs_mark(t.form) => {
                if crate::text::looks_binary(head) { Type { form: Form::Name, ..t } } else { plain(t.kind) }
            }
            Some(t) if matches!(t.form, Form::Text(_) | Form::Markdown | Form::Csv | Form::Html | Form::Subtitles) && crate::text::looks_binary(head) => Type { form: Form::Name, ..t },
            Some(t) => t,
            None if head.is_empty() || crate::text::looks_binary(head) => UNKNOWN,
            None => plain(Kind::File),
        };
    };
    let Some(t) = named else { return seen };
    use Form::*;
    let fits = match seen.form {
        Zip => matches!(t.form, Docx | Pptx | Xlsx | Xlsb | Odt | Odp | Ods | Epub | Iwork | Zip | Name),
        Doc => matches!(t.form, Doc | Xls | Ppt | OutlookMail | Name | Docx | Xlsx | Pptx),
        Picture => matches!(t.form, Picture | Name),
        Sound | Video => matches!(t.form, Sound | Video | Name),
        Name => matches!(t.form, TarGz | Name),
        _ => t.form == seen.form,
    };
    if fits { t } else { seen }
}

fn plain(kind: Kind) -> Type {
    t(Form::Text(""), if matches!(kind, Kind::Code) { kind } else if kind == Kind::File { Kind::File } else { Kind::Document }, "text/plain")
}

fn needs_mark(f: Form) -> bool {
    use Form::*;
    matches!(f, Pdf | Djvu | Docx | Pptx | Xlsx | Xlsb | Epub | Iwork | Zip | TarGz | Rtf | OutlookMail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_name_and_by_look() {
        assert_eq!(by_name("Report.PDF").unwrap().form, Form::Pdf);
        assert_eq!(by_name("a.tar.gz").unwrap().form, Form::TarGz);
        assert_eq!(by_name("v1.2.docx").unwrap().form, Form::Docx);
        assert_eq!(by_name("Dockerfile").unwrap().kind, Kind::Code);
        assert!(by_name("holiday").is_none() && by_name("x.unheardof").is_none() && by_name("ends.").is_none());
        // a wrong name: what is in it counts
        assert_eq!(settle("photo.txt", "", &[0xFF, 0xD8, 0xFF, 0xE0]).form, Form::Picture);
        assert_eq!(settle("notes.pdf", "", b"just some words").form, Form::Text(""));
        assert_eq!(settle("thing", "", b"just some words").form, Form::Text(""));
        assert_eq!(settle("thing.txt", "", &[0, 1, 2, 3, 0, 0, 7, 0, 9]).form, Form::Name);
        assert_eq!(settle("a.docx", "", b"PK\x03\x04").form, Form::Docx);
        assert_eq!(settle("raw.cr2", "", b"II*\0").mime, "image/x-raw");
        assert_eq!((settle("book.bin", "", b"AT&TFORM....DJVM").form, settle("book.djvu", "", b"gone wrong").form), (Form::Djvu, Form::Text("")));
        assert_eq!(settle("attachment", "application/pdf", b"%PDF-1.4").form, Form::Pdf);
        assert_eq!(settle("empty.txt", "", b"").form, Form::Text(""));
    }
}
