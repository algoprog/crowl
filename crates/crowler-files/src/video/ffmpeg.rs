//! ffmpeg, when it is installed: for the films the system does not know, and for all of them on Linux.

use std::io::{BufRead, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use image::RgbImage;

use super::{Film, Frame, GLANCE, GLANCES, glances, wide_apart};
use crate::Res;

/// Where it is on this computer. An app is not told of all the folders a terminal knows.
pub(crate) fn find() -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let known = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let more = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin", "/snap/bin"].map(PathBuf::from);
    // never from the folder Crowler happens to be started in
    known.into_iter().chain(more).filter(|f| f.is_absolute()).map(|f| f.join(name)).find(|p| p.is_file())
}

/// What the file is, by its first bytes. Only these: ffmpeg also takes lists of other files and addresses for films.
fn format(path: &Path) -> Res<&'static str> {
    let mut b = vec![];
    std::fs::File::open(path)?.take(1024).read_to_end(&mut b)?;
    let at = |i: usize, w: &[u8]| b.get(i..i + w.len()) == Some(w);
    Ok(match () {
        _ if at(0, &[0x1A, 0x45, 0xDF, 0xA3]) => "matroska",
        _ if at(0, b"RIFF") && at(8, b"AVI ") => "avi",
        _ if [&b"ftyp"[..], b"moov", b"mdat", b"wide", b"free", b"skip"].iter().any(|w| at(4, w)) => "mov",
        _ if at(0, b"FLV") => "flv",
        _ if at(0, b"OggS") => "ogg",
        _ if at(0, &[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11]) => "asf",
        _ if at(0, &[0, 0, 1, 0xBA]) => "mpeg",
        // packets of 188 bytes, or of 192 on a camera's card
        _ if at(0, &[0x47]) && at(188, &[0x47]) && at(376, &[0x47]) || at(4, &[0x47]) && at(196, &[0x47]) && at(388, &[0x47]) => "mpegts",
        _ => bail!("not a film ffmpeg is asked about"),
    })
}

/// Seconds from one picture to the next as they are handed over, whatever they were in the film. Since version 6.1 ffmpeg
/// fills the time for which a picture is shown with copies of it: none is shown for longer than this.
const APART: u32 = 100_000;

/// What ffmpeg says on the way.
enum Told {
    Seconds(f64),
    /// The next picture: when it is shown, and its size.
    Next(f64, u32, u32),
}

fn told(line: &str) -> Option<Told> {
    let after = |s: &str| line.split_once(s).map(|x| x.1.trim_start());
    if let Some(t) = after("Duration: ") {
        let t: Vec<f64> = t.split(',').next()?.split(':').filter_map(|x| x.trim().parse().ok()).collect();
        return if let [h, m, s] = t[..] { Some(Told::Seconds(h * 3600.0 + m * 60.0 + s)) } else { None };
    }
    if !line.contains("showinfo") {
        return None;
    }
    let at = after("pts_time:")?.split(' ').next()?.parse().ok()?;
    let (w, h) = after(" s:")?.split(' ').next()?.split_once('x')?;
    Some(Told::Next(at, w.parse().ok()?, h.parse().ok()?))
}

/// Runs it on the pictures of one film and hands over each as it comes. The length of the film, when it said it.
#[allow(clippy::too_many_arguments)]
fn run(program: &Path, path: &Path, before: &[&str], which: &str, most: u32, after: &[&str], threads: u32, until: Instant, each: &mut dyn FnMut(Frame)) -> Res<f64> {
    let mut file = std::ffi::OsString::from("file:");
    file.push(path);
    // upright and with square dots. The times are told beside; the pictures themselves come one after the other
    let filter = format!("{which}scale=iw*sar:ih,scale='if(gte(iw,ih),min({most},iw),-2)':'if(gte(iw,ih),-2,min({most},ih))',setsar=1,showinfo,settb=1/1,setpts=N*{APART}");
    let mut c = Command::new(program);
    c.args(["-nostdin", "-hide_banner", "-nostats", "-loglevel", "info", "-threads", &threads.max(1).to_string()]).args(before);
    c.args(["-protocol_whitelist", "file", "-f", format(path)?, "-i"]).arg(file);
    c.args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf", &filter, "-r", &format!("1/{APART}")]).args(after).args(["-c:v", "rawvideo", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // no black window
        c.creation_flags(0x0800_0000);
    }
    let mut c = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (mut out, err) = (c.stdout.take().context("no way out")?, c.stderr.take().context("no way out")?);
    let (tell, says) = sync_channel::<Told>(4096);
    let (hand, pictures) = sync_channel::<Frame>(4);
    std::thread::spawn(move || BufReader::new(err).split(b'\n').map_while(Result::ok).filter_map(|l| told(&String::from_utf8_lossy(&l))).try_for_each(|t| tell.send(t)));
    let reader = std::thread::spawn(move || read(&mut out, &says, &hand));
    // one that hangs, or has more to do than there is time for, is ended; what it made until then counts
    while let Ok(f) = pictures.recv_timeout(until.saturating_duration_since(Instant::now())) {
        each(f);
    }
    drop(pictures);
    let _ = c.kill();
    let _ = c.wait();
    reader.join().unwrap_or(Ok(0.0))
}

fn read(out: &mut impl std::io::Read, says: &Receiver<Told>, hand: &std::sync::mpsc::SyncSender<Frame>) -> Res<f64> {
    let mut seconds = 0.0;
    while let Ok(t) = says.recv() {
        let (at, w, h) = match t {
            Told::Seconds(s) => {
                seconds = s;
                continue;
            }
            Told::Next(at, w, h) => (at, w, h),
        };
        if w == 0 || h == 0 || w > 8192 || h > 8192 {
            break;
        }
        let mut px = vec![0; w as usize * h as usize * 3];
        if out.read_exact(&mut px).is_err() {
            break;
        }
        let img = crate::picture::from_raw(w, h, px)?;
        if hand.send(Frame { at: (at.max(0.0) * 1000.0).ceil() as u32, img }).is_err() {
            break;
        }
    }
    Ok(seconds)
}

pub(super) fn film(program: &Path, path: &Path, threads: u32, until: Instant) -> Res<(Film, Vec<Frame>)> {
    let mut frames: Vec<Frame> = vec![];
    // the frames that stand by themselves are decoded, the others passed over. How long the film is comes out on the
    // way: so one a second at first, and when there are too many, every second one goes and half as many come
    let mut every = 1.0;
    let mut each = |f: Frame| {
        let t = f.at as f64 / 1000.0;
        if frames.last().is_none_or(|l| t - l.at as f64 / 1000.0 >= every * 0.9) {
            frames.push(f);
        }
        if frames.len() >= GLANCES * 2 {
            let mut n = 0;
            frames.retain(|_| {
                n += 1;
                n % 2 == 1
            });
            every *= 2.0;
        }
    };
    let seconds = run(program, path, &["-skip_frame", "nokey"], "", GLANCE, &[], threads, until, &mut each)?;
    let seconds = if seconds > 0.0 { seconds } else { frames.last().map_or(0.0, |f| f.at as f64 / 1000.0) };
    let far = wide_apart(seconds);
    let at = glances(seconds);
    let missed = at.iter().filter(|t| !frames.iter().any(|f| (f.at as f64 / 1000.0 - **t).abs() < far)).count();
    if missed * 4 > at.len() {
        // hardly any stand by themselves: all of it, then
        let step = (seconds / 60.0).max(1.0);
        run(program, path, &[], &format!("fps=1/{step},"), GLANCE, &[], threads, until, &mut |f| frames.push(f))?;
    }
    let Some(first) = frames.first() else { bail!("no frame of it can be shown") };
    let (width, height) = size(program, path, threads, until).unwrap_or(first.img.dimensions());
    Ok((Film { seconds, width, height, moments: vec![] }, frames))
}

/// How large it is, by its first picture.
fn size(program: &Path, path: &Path, threads: u32, until: Instant) -> Option<(u32, u32)> {
    let mut s = None;
    run(program, path, &["-skip_frame", "nokey"], "", 8192, &["-frames:v", "1"], threads, until, &mut |f| s = Some(f.img.dimensions())).ok()?;
    s
}

pub(super) fn frame(program: &Path, path: &Path, at: u32, most: u32, threads: u32, until: Instant) -> Res<RgbImage> {
    // a little before: frames are not shown on the millisecond
    let from = format!("{:.3}", (at as f64 / 1000.0 - 0.002).max(0.0));
    let mut one = None;
    run(program, path, &["-ss", &from], "", most, &["-frames:v", "1"], threads, until.min(Instant::now() + Duration::from_secs(20)), &mut |f| one = Some(f.img))?;
    one.context("no frame of it can be shown")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_says() {
        assert!(matches!(told("  Duration: 01:02:03.50, start: 0.000000, bitrate: 325 kb/s"), Some(Told::Seconds(s)) if s == 3723.5));
        assert!(told("  Duration: N/A, bitrate: N/A").is_none());
        let l = "[Parsed_showinfo_3 @ 0x600] n:   7 pts:  90112 pts_time:7.04    pos:   514 fmt:rgb24 sar:1/1 s:256x144 i:P iskey:1 type:I checksum:AA";
        assert!(matches!(told(l), Some(Told::Next(t, 256, 144)) if t == 7.04));
        assert!(told("[Parsed_showinfo_3 @ 0x600] config in time_base: 1/12800, frame_rate: 25/1").is_none());
    }

    #[test]
    fn lists_and_addresses_are_no_films() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.avi");
        for b in [&b"#EXTM3U\n#EXTINF:10,\nhttp://127.0.0.1/a.ts\n"[..], b"ffconcat version 1.0\nfile /etc/hosts\n", b""] {
            std::fs::write(&f, b).unwrap();
            assert!(format(&f).is_err());
        }
        std::fs::write(&f, b"RIFF\x10\0\0\0AVI LIST").unwrap();
        assert_eq!(format(&f).unwrap(), "avi");
    }
}
