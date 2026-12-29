//! `step --out <file>.mp4` or `.gif`: a screen filmed while the session steps. A picture starts
//! at the simulated time the glass changed, so the video runs at the board's speed however slow
//! the run is, and a glass that rests adds none. Each picture is packed as it is taken, so a long
//! film holds no raw pixels. A step to the same file, from where the last one ended, goes on with
//! the film, which is how a press lands inside it.

mod gif;
mod mp4;

use std::path::{Path, PathBuf};

use orbe_session::{Code, Error, Glass, Live, Progress, time_text};

/// The least time between two pictures. A phone draws 60 a second, and a browser slows a GIF whose
/// pictures are under 20 ms apart. A change that comes sooner shows in the next picture.
const APART_PS: u64 = 16_000_000_000;
const GIF_APART_PS: u64 = 20_000_000_000;

/// The width a small screen is enlarged to at least half of, so a phone does not blur its dots.
const WIDE: usize = 768;

pub(super) struct Video {
    /// The file as the command names it, and where it is.
    shown: PathBuf,
    file: PathBuf,
    screen: usize,
    from_ps: u64,
    /// The time the film has reached.
    at_ps: u64,
    /// When each picture starts, and the last one's glass.
    starts: Vec<u64>,
    last: Glass,
    apart_ps: u64,
    size: (usize, usize),
    film: Film,
}

enum Film {
    Mp4(Box<mp4::Film>),
    Gif(gif::Film),
}

fn refuse(message: String, hint: impl Into<String>) -> Error {
    Error::new(Code::Usage, message, hint)
}

/// Which of `screens` `name` asks for: the one so named, the only one inside the part so named, or
/// the scene's only one.
fn pick(screens: &[String], name: Option<&str>) -> Result<usize, Error> {
    let inside = |screen: &str, name: &str| {
        (screen.strip_prefix(name)).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    let asked = |screen: &String| name.is_none_or(|name| inside(screen, name));
    let mut found = (0..screens.len()).filter(|&k| asked(&screens[k]));
    let all = format!("the scene's screens: {}", screens.join(", "));
    match (found.next(), found.next(), name) {
        (Some(k), None, _) => Ok(k),
        _ if screens.is_empty() => Err(refuse("the scene has no screen to film".into(), "")),
        (None, _, Some(name)) => Err(refuse(format!("`{name}` is no screen"), all)),
        _ => Err(refuse("name one screen with `--screen`".into(), all)),
    }
}

impl Video {
    /// The film a step to `out` goes on with, `old` when it is of that file and screen and ends
    /// now, else a new one that starts with what the glass shows.
    pub(super) fn film(
        old: Option<Video>,
        live: &Live,
        cwd: &Path,
        out: &Path,
        screen: Option<&str>,
    ) -> Result<Video, Error> {
        let screen = pick(live.screens(), screen)?;
        let now = live.report(orbe_session::Data::None).t_ps;
        let glass = live.glass(screen).expect("the scene has that screen");
        let file = cwd.join(out);
        if let Some(old) = old
            && (&old.file, old.screen, old.at_ps) == (&file, screen, now)
        {
            return Ok(old);
        }
        if !file.parent().is_some_and(Path::is_dir) {
            let message = format!("cannot write `{}`: its folder is not there", out.display());
            return Err(Error::new(Code::IoError, message, ""));
        }
        let (width, height) = (usize::from(glass.width), usize::from(glass.height));
        // Even, so each dot has colour of its own in a video that keeps one for 2 by 2 pixels.
        let scale = (WIDE / width / 2 * 2).max(2);
        let (film, apart_ps, scale) = match out.extension().and_then(|e| e.to_str()) {
            Some("mp4") => {
                let film = mp4::Film::new(width, height, scale)
                    .map_err(|why| refuse(format!("cannot film this screen: {why}"), ""))?;
                (Film::Mp4(Box::new(film)), APART_PS, scale)
            }
            Some("gif") => {
                let scale = if width < 256 { 4 } else { 1 };
                let film = gif::Film::new(width, height, scale);
                (Film::Gif(film), GIF_APART_PS, scale)
            }
            _ => {
                let message = format!("`{}` is not a video orbe writes", out.display());
                return Err(refuse(message, "name it `.mp4` or `.gif`"));
            }
        };
        let mut video = Video {
            shown: out.to_path_buf(),
            file,
            screen,
            from_ps: now,
            at_ps: now,
            starts: Vec::new(),
            last: glass.clone(),
            apart_ps,
            size: (width * scale, height * scale),
            film,
        };
        video.take(now, glass);
        Ok(video)
    }

    /// Looks at the glass after a slice, and takes a picture when it changed.
    pub(super) fn see(&mut self, now: u64, progress: &Progress<'_>) {
        let since = now - self.starts.last().expect("a film starts with a picture");
        if since >= self.apart_ps {
            let glass = progress.glass(self.screen);
            if glass != self.last {
                self.take(now, glass);
            }
        }
    }

    fn take(&mut self, now: u64, glass: Glass) {
        // A backlight's share of full light, as an sRGB screen encodes it.
        let light = (glass.light.clamp(0.0, 1.0).powf(1.0 / 2.2) * 256.0) as u32;
        let dots: Vec<[u8; 3]> = (glass.rgba.as_chunks::<4>().0.iter())
            .map(|&[r, g, b, _]| [r, g, b].map(|c| (u32::from(c) * light >> 8) as u8))
            .collect();
        match &mut self.film {
            Film::Mp4(film) => film.add(&dots),
            Film::Gif(film) => film.add(dots),
        }
        self.starts.push(now);
        self.last = glass;
    }

    /// Writes the whole film up to `now`, and says what it is.
    pub(super) fn write(&mut self, now: u64) -> Result<String, Error> {
        self.at_ps = now;
        let starts = self.starts.iter().map(|at| at - self.from_ps);
        let ms: Vec<u64> = (starts.chain([now - self.from_ps]))
            .map(|ps| (ps + 500_000_000) / 1_000_000_000)
            .collect();
        let bytes = match &self.film {
            Film::Mp4(film) => film.file(&ms),
            Film::Gif(film) => film.file(&ms),
        };
        let shown = self.shown.display();
        std::fs::write(&self.file, &bytes).map_err(|error| {
            Error::new(
                Code::IoError,
                format!("cannot write `{shown}`: {error}"),
                "",
            )
        })?;
        Ok(format!(
            "{shown}, t={} to t={} at the board's speed, {}x{}, {} pictures, {} kB",
            time_text(self.from_ps),
            time_text(now),
            self.size.0,
            self.size.1,
            self.starts.len(),
            bytes.len().div_ceil(1000),
        ))
    }
}
