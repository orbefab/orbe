//! `step --chip-time`: which functions of a sketch took its chip's time.
//!
//! The engine looks at where each CPU stands at set times ([`orbe_mcu::Place`]), the same for
//! every chip. This names the function of each look, and of the calls it is inside of, from the
//! ELF the build leaves beside the firmware. A compiler folds a function called once into its
//! caller, so the names come from the debug lines, which keep the functions folded in, and from
//! the symbols where a file has none.
//!
//! Each look counts once, for the innermost function of the sketch it is inside of. So the line
//! of a function holds the library code it calls, and not the sketch's other functions.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use addr2line::gimli::{Dwarf, EndianSlice, LittleEndian};
use object::elf::{FileHeader32, PT_LOAD, SHF_COMPRESSED, SHT_SYMTAB, STT_FUNC, STT_NOTYPE};
use object::read::elf::{FileHeader, ProgramHeader, SectionHeader, Sym};
use orbe_engine::name::Name;
use orbe_mcu::Place;

use super::Open;
use crate::reply::{ChipShare, ChipTime};

type Le = object::LittleEndian;

/// How many ps there are to a look, 10 us. A second is 100,000 looks, so a share is within 0.3
/// of a percent. `ORBE_CHIP_TIME_NS` sets another, to check the shares against more looks.
pub(super) fn every() -> u64 {
    let set = std::env::var("ORBE_CHIP_TIME_NS").ok();
    set.and_then(|ns| ns.parse::<u64>().ok())
        .map_or(10_000_000, |ns| ns.max(1) * 1000)
}

/// How often each CPU of each chip stood at each place.
pub(super) struct Places(BTreeMap<String, BTreeMap<Place, u64>>);

impl Places {
    pub(super) fn new() -> Places {
        Places(BTreeMap::new())
    }

    pub(super) fn add(&mut self, chips: Vec<(Name, Vec<Place>)>) {
        for (chip, places) in chips {
            let seen = self.0.entry(chip.as_str().to_string()).or_default();
            for place in places {
                *seen.entry(place).or_default() += 1;
            }
        }
    }
}

impl Open {
    /// Where the time of each CPU went, once a step that was asked has run.
    pub(super) fn chip_time(&mut self) -> Option<Vec<ChipTime>> {
        let places = self.places.take()?;
        let chips = places
            .0
            .into_iter()
            .filter(|(_, places)| !places.is_empty());
        Some(
            chips
                .flat_map(|(chip, places)| self.time_of(&chip, &places))
                .collect(),
        )
    }

    fn time_of(&self, chip: &str, places: &BTreeMap<Place, u64>) -> Vec<ChipTime> {
        let board = chip.split("__").next().unwrap_or(chip);
        let elf = self.elf_of(board);
        let names = elf.as_ref().ok().and_then(|elf| Names::read(elf));
        let unnamed = match (&elf, &names) {
            (Err(why), _) => Some(why.clone()),
            (Ok(_), None) => Some("the ELF beside the firmware does not read".to_string()),
            _ => None,
        };
        let names = names.unwrap_or_default();
        let two = places.keys().any(|place| place.cpu > 0);
        let mut cpus: BTreeMap<u8, Tally> = BTreeMap::new();
        for (place, &count) in places {
            cpus.entry(place.cpu).or_default().add(&names, place, count);
        }
        let named = |(cpu, tally): (u8, Tally)| ChipTime {
            cpu: match two {
                true => format!("{board}, core {cpu}"),
                false => board.to_string(),
            },
            unnamed: unnamed.clone(),
            shares: tally.shares(),
        };
        cpus.into_iter().map(named).collect()
    }

    /// The ELF of the build that made the firmware of scene part `board`, or why there is none.
    fn elf_of(&self, board: &str) -> Result<Vec<u8>, String> {
        let firmware = firmware(&self.files, Path::new(&self.scene), board)
            .ok_or("its firmware is not a file of the scene")?;
        let image = self.files.read(&firmware).map_err(|e| e.to_string())?;
        if image.starts_with(b"\x7fELF") {
            return Ok(image);
        }
        let stem = firmware.with_extension("");
        let stem = match stem.extension() {
            Some(kind) if kind == "merged" => stem.with_extension(""),
            _ => stem,
        };
        let path = PathBuf::from(format!("{}.elf", stem.display()));
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let elf = (self.files.read(&path)).map_err(|_| {
            format!("to name its functions, keep the build's {name} beside the firmware")
        })?;
        match made(&elf, &image) {
            true => Ok(elf),
            false => Err(format!("{name} is from another build than the firmware")),
        }
    }
}

/// The firmware file a scene names for its part `board`.
fn firmware(files: &orbe_scene::Files, scene: &Path, board: &str) -> Option<PathBuf> {
    let text = String::from_utf8(files.read(scene).ok()?).ok()?;
    let params = orbe_scene::read_value(&text).ok()?;
    let part = &params["parts"][board];
    let file = (part.get("firmware").or(part.get("app")))?.as_str()?;
    Some(scene.parent()?.join(file))
}

/// Whether `elf` is the ELF `image` was made from. An ESP image holds its ELF's SHA-256, and
/// an Intel HEX file holds the ELF's own bytes.
fn made(elf: &[u8], image: &[u8]) -> bool {
    if !image.starts_with(b":") {
        let sha = orbe_engine::blob::Sha256::of(elf);
        return [0xB0, 0x1_00B0]
            .iter()
            .any(|&at| (image.get(at..at + 32)).is_some_and(|held| held == sha.bytes()));
    }
    let byte = |text: &[u8]| u8::from_str_radix(std::str::from_utf8(text).ok()?, 16).ok();
    let mut flash = BTreeMap::new();
    for line in image.split(|&b| b == b'\n').filter(|line| line.len() > 10) {
        let bytes: Vec<u8> = line[1..].chunks_exact(2).filter_map(byte).collect();
        if let [len, high, low, 0, data @ ..] = &bytes[..] {
            let at = usize::from(u16::from_be_bytes([*high, *low]));
            let data = data.iter().take(usize::from(*len));
            flash.extend(data.enumerate().map(|(k, &b)| (at + k, b)));
        }
    }
    let Ok(header) = FileHeader32::<Le>::parse(elf) else {
        return false;
    };
    let segments = header.program_headers(Le {}, elf).unwrap_or_default();
    let held = |at: usize, data: &[u8]| {
        (data.iter().enumerate()).all(|(k, b)| flash.get(&(at + k)) == Some(b))
    };
    let mut loads = segments.iter().filter(|s| s.p_type(Le {}) == PT_LOAD);
    !flash.is_empty()
        && loads.all(|s| {
            let data = s.data(Le {}, elf).unwrap_or_default();
            // The fuses and the EEPROM go in files of their own.
            s.p_paddr(Le {}) >= 0x80_0000 || held(s.p_paddr(Le {}) as usize, data)
        })
}

/// A function on the way to where a CPU stands.
#[derive(Clone)]
struct Function {
    name: String,
    /// The source is the sketch's own, not a library's, the board core's or the compiler's.
    own: bool,
    /// The library whose folder holds the source.
    library: Option<String>,
}

impl Function {
    /// Its name after its library's, such as `Adafruit_GFX_Library fillCircle`, or the library
    /// alone for an interrupt, whose name is a number.
    fn label(&self) -> String {
        match &self.library {
            Some(library) if interrupt(&self.name) => library.clone(),
            Some(library) => format!("{library} {}", self.name),
            None => self.name.clone(),
        }
    }
}

/// The functions of an ELF, by address.
#[derive(Default)]
struct Names<'a> {
    lines: Option<addr2line::Context<EndianSlice<'a, LittleEndian>>>,
    /// Each code symbol's address and name, by address.
    symbols: Vec<(u32, String)>,
}

impl<'a> Names<'a> {
    fn read(elf: &'a [u8]) -> Option<Names<'a>> {
        let header = FileHeader32::<Le>::parse(elf).ok()?;
        let sections = header.sections(Le {}, elf).ok()?;
        let table = sections.symbols(Le {}, elf, SHT_SYMTAB).ok()?;
        let mut symbols: Vec<(u32, String)> = (table.iter())
            .filter(|s| matches!(s.st_type(), STT_FUNC | STT_NOTYPE))
            .filter(|s| {
                let section = sections.section(object::SectionIndex(s.st_shndx(Le {}).0.into()));
                section.is_ok_and(|s| s.sh_flags(Le {}).contains(object::elf::SHF_EXECINSTR))
            })
            .filter_map(|s| {
                let name = std::str::from_utf8(s.name(Le {}, table.strings()).ok()?).ok()?;
                let plain = !name.is_empty() && !name.starts_with(['.', '$']);
                plain.then(|| (s.st_value(Le {}), name.to_string()))
            })
            .collect();
        symbols.sort();
        symbols.dedup_by_key(|symbol| symbol.0);
        let section = |id: addr2line::gimli::SectionId| {
            let data = (sections.section_by_name(Le {}, id.name().as_bytes()))
                .filter(|(_, s)| !s.sh_flags(Le {}).contains(SHF_COMPRESSED))
                .and_then(|(_, s)| s.data(Le {}, elf).ok());
            Ok::<_, addr2line::gimli::Error>(EndianSlice::new(
                data.unwrap_or_default(),
                LittleEndian,
            ))
        };
        let lines = Dwarf::load(section)
            .ok()
            .and_then(|dwarf| addr2line::Context::from_dwarf(dwarf).ok());
        Some(Names { lines, symbols })
    }

    /// The symbol whose code holds `pc`.
    fn symbol(&self, pc: u32) -> Option<&(u32, String)> {
        let k = self.symbols.partition_point(|&(at, _)| at <= pc);
        self.symbols.get(k.checked_sub(1)?)
    }

    /// The functions at `pc`, those folded into others first.
    fn at(&self, pc: u32) -> Vec<Function> {
        let mut found = Vec::new();
        if let Some(lines) = &self.lines
            && let Ok(mut frames) = lines.find_frames(u64::from(pc)).skip_all_loads()
        {
            while let Ok(Some(frame)) = frames.next() {
                if let Some(function) = &frame.function
                    && let Ok(name) = function.raw_name()
                {
                    let file = frame.location.and_then(|at| at.file).unwrap_or_default();
                    let library = (file.split_once("/libraries/"))
                        .and_then(|(_, in_it)| in_it.split('/').next().map(String::from));
                    found.push(Function {
                        name: plain(&name),
                        own: library.is_none() && own(file),
                        library,
                    });
                }
            }
        }
        if found.is_empty()
            && let Some((_, name)) = self.symbol(pc)
        {
            found.push(Function {
                name: plain(name),
                own: false,
                library: None,
            });
        }
        found
    }

    /// The functions `place` is inside of, innermost first, up to an interrupt's own.
    fn chain(&self, place: &Place) -> Vec<Function> {
        let mut chain = self.at(place.pc);
        let (mut pc, mut callers) = (place.pc, &place.callers[..]);
        while !callers.is_empty() && !chain.last().is_some_and(|f| interrupt(&f.name)) {
            let here = self.symbol(pc).map(|&(at, _)| at);
            let real = |called: Option<u32>| called.is_none() || called == here;
            // A function that ends in a jump to another left no call to that one, so then the
            // nearest call stands.
            let k = (callers.iter().position(|c| real(c.called))).unwrap_or(0);
            // The call is just before where it returns to.
            pc = callers[k].returns - 1;
            chain.extend(self.at(pc));
            callers = &callers[k + 1..];
        }
        chain
    }
}

/// Whether a source file is the sketch's: its `.ino`, or a file the Arduino build copied from
/// the sketch's folder.
fn own(file: &str) -> bool {
    file.ends_with(".ino") || file.contains("/sketch/")
}

/// Whether a function is the entry of an interrupt: an AVR vector, or FreeRTOS's on Xtensa.
fn interrupt(name: &str) -> bool {
    name.starts_with("__vector_") || name.starts_with("_xt_") || name.starts_with("_frxt_int")
}

/// Whether a function waits for time to pass, or runs when no task has work.
fn waits(name: &str) -> bool {
    const WAITS: [&str; 5] = [
        "delay",
        "delayMicroseconds",
        "vTaskDelay",
        "prvIdleTask",
        "esp_vApplicationIdleHook",
    ];
    WAITS.contains(&name)
}

/// A C++ symbol as the source writes it, such as `Adafruit_GFX::fillCircle`, with no arguments.
/// Any other name stays, without the `.part.3` a compiler adds.
fn plain(name: &str) -> String {
    let name = name.split('.').next().unwrap_or(name);
    let Some(mut rest) = name.strip_prefix("_Z") else {
        return name.to_string();
    };
    rest = rest.trim_start_matches(['N', 'K', 'L']);
    let mut words: Vec<&str> = Vec::new();
    loop {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let Some((word, after)) = (rest[..digits].parse::<usize>().ok())
            .and_then(|len| rest[digits..].split_at_checked(len))
        else {
            break;
        };
        words.push(word);
        rest = after;
    }
    match (&words[..], rest.starts_with(['C', 'D'])) {
        ([], _) => name.to_string(),
        ([.., class], true) => format!("{class}::{class}"),
        (words, false) => words.join("::"),
    }
}

/// How many looks each line got, and each part of it.
#[derive(Default)]
struct Tally(BTreeMap<String, (u64, BTreeMap<String, u64>)>);

impl Tally {
    fn add(&mut self, names: &Names, place: &Place, count: u64) {
        let chain = names.chain(place);
        let sketch = chain.iter().position(|f| f.own);
        let inner = &chain[..sketch.unwrap_or(chain.len())];
        let (line, within) = if place.waiting {
            ("waiting", "asleep".to_string())
        } else if let Some(wait) = inner.iter().find(|f| waits(&f.name)) {
            ("waiting", wait.name.clone())
        } else if let Some(k) = sketch {
            let calls = inner.last().map_or("itself".to_string(), Function::label);
            (&chain[k].name[..], calls)
        } else if let Some(entry) = chain.iter().find(|f| interrupt(&f.name)) {
            ("interrupts", entry.label())
        } else {
            let root = chain.last().map_or("no name".to_string(), Function::label);
            ("the rest", root)
        };
        let (all, parts) = self.0.entry(line.to_string()).or_default();
        *all += count;
        *parts.entry(within).or_default() += count;
    }

    fn shares(self) -> Vec<ChipShare> {
        let all: u64 = self.0.values().map(|(count, _)| count).sum();
        let share = |count: u64| count as f64 / all as f64;
        let mut shares: Vec<ChipShare> = (self.0.into_iter())
            .map(|(name, (count, parts))| {
                let mut within: Vec<(String, f64)> = parts
                    .into_iter()
                    .map(|(name, n)| (name, share(n)))
                    .collect();
                within.sort_by(|a, b| b.1.total_cmp(&a.1));
                ChipShare {
                    name,
                    share: share(count),
                    within,
                }
            })
            .collect();
        shares.sort_by(|a, b| b.share.total_cmp(&a.share));
        shares
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_symbol_reads_as_the_source_writes_it() {
        for (symbol, name) in [
            (
                "_ZN12Adafruit_GFX10fillCircleEiiij",
                "Adafruit_GFX::fillCircle",
            ),
            ("_Z8drawBallv", "drawBall"),
            (
                "_ZN16Adafruit_SSD1306C2EhhP7TwoWire",
                "Adafruit_SSD1306::Adafruit_SSD1306",
            ),
            (
                "_ZN16Adafruit_SSD13069drawPixelEiij.part.9",
                "Adafruit_SSD1306::drawPixel",
            ),
            ("__vector_24", "__vector_24"),
            ("loop", "loop"),
        ] {
            assert_eq!(plain(symbol), name);
        }
    }

    /// A return address left on the stack by an older call never joins the chain, and an
    /// interrupt's own calls end at it.
    #[test]
    fn a_chain_leaves_out_a_stale_return_address() {
        let names = Names {
            lines: None,
            symbols: [
                (0, "main"),
                (100, "draw"),
                (200, "pixel"),
                (300, "__vector_16"),
            ]
            .map(|(at, name)| (at, name.to_string()))
            .into(),
        };
        let caller = |returns, called| orbe_mcu::Caller { returns, called };
        let chain = |pc, callers| {
            let place = Place {
                cpu: 0,
                waiting: false,
                pc,
                callers,
            };
            let chain = names.chain(&place).into_iter();
            chain.map(|function| function.name).collect::<Vec<_>>()
        };
        let calls = vec![
            caller(310, Some(100)),
            caller(120, Some(200)),
            caller(40, Some(100)),
        ];
        assert_eq!(chain(210, calls.clone()), ["pixel", "draw", "main"]);
        assert_eq!(chain(310, calls), ["__vector_16"]);
    }
}
