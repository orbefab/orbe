//! `step --chip-time`: which functions of a sketch took its chip's time.
//!
//! The engine looks at where each CPU stands at set times, the same for every chip. This names
//! the function of each look, and the calls it is inside of, from the ELF the build leaves
//! beside the firmware. A compiler folds a function called once into its caller, so the names
//! come from the debug info, which keeps the folded ones, and else from the symbols.
//!
//! Each look counts once, for the innermost function of the sketch it is inside of. So a
//! function's line holds the library code it calls, and not the sketch's other functions.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use addr2line::gimli::{self, AttributeValue, Dwarf, EndianSlice, LittleEndian, UnitOffset};
use cpp_demangle::{DemangleOptions, Symbol};
use object::read::elf::ElfFile32;
use object::{Object, ObjectSection, ObjectSymbol, SectionKind, SymbolKind};
use orbe_mcu::{Doing, Place};
use orbe_session::{ChipTime, Files, Live, Places, Share};

/// The most lines a CPU's list prints, and the least share of a line and of a part of one.
const LINES: usize = 9;
const LEAST: f64 = 0.01;

/// Ends the looks at `live`, which has `scene` open, and says where each CPU's time went.
pub(super) fn end(live: &mut Live, scene: &Path) -> Vec<ChipTime> {
    let mut times = Vec::new();
    live.end_looks(|board, places, images| {
        let ran = match places.is_empty() {
            true => Err("it ran no code in this step".to_string()),
            false => Ok(()),
        };
        let named = ran.and_then(|()| elf_of(scene, board)).and_then(|(file, elf)| {
            let names = Names::read(&elf)
                .filter(|names| images.iter().any(|image| holds(image, names.code)))
                .ok_or(format!(
                    "{file} is from another build than the firmware that runs, so build again and `orbe open`"
                ))?;
            let sketch = names.sketch().ok_or(format!(
                "{file} does not say which functions are the sketch's, so build with debug info: `-g`, or in platformio.ini `build_flags = -g` and `build_unflags = -flto`"
            ))?;
            Ok(time_of(board, &names, &sketch, places))
        });
        match named {
            Ok(cpus) => times.extend(cpus),
            Err(why) => times.push(ChipTime {
                cpu: board.to_string(),
                unnamed: Some(why),
                shares: Vec::new(),
            }),
        }
    });
    times
}

/// The build's ELF of the firmware of scene part `board`, and its file's name.
fn elf_of(scene: &Path, board: &str) -> Result<(String, Vec<u8>), String> {
    let folder = scene.parent().unwrap_or(Path::new(""));
    let firmware = (orbe_scene::read_paths(&Files::disk(), scene)
        .file_paths
        .iter())
    .find(|found| {
        let (part, param) = found.site.split_once('.').unwrap_or_default();
        part == board && matches!(param.rsplit('.').next(), Some("firmware" | "app"))
    })
    .map(|found| {
        folder
            .join(&found.file)
            .with_file_name("")
            .join(&found.path)
    })
    .ok_or("the scene names no firmware file for it")?;
    // Arduino also writes the sketch in one file with the bootloader.
    let stem = firmware.with_extension("");
    let stem = match stem.extension().and_then(|kind| kind.to_str()) {
        Some("merged" | "with_bootloader") => stem.with_extension(""),
        _ => stem,
    };
    let path = PathBuf::from(format!("{}.elf", stem.display()));
    let name = |path: &Path| path.file_name().unwrap_or_default().display().to_string();
    let elf = orbe_scene::read_file(&path).map_err(|_| {
        format!(
            "to name the functions, keep the build's {} beside {}",
            name(&path),
            name(&firmware)
        )
    })?;
    Ok((name(&path), elf))
}

/// Whether `image` holds `code` in one piece.
fn holds(image: &[u8], code: &[u8]) -> bool {
    image.windows(code.len()).any(|bytes| bytes == code)
}

/// A function on the way to where a CPU stands, and the source file it stands in there.
struct Function {
    /// As the compiler writes it, such as `_Z8drawBallv`.
    name: String,
    file: String,
    /// An address in it, and its entry in the debug info there.
    entry: Option<(u32, UnitOffset)>,
}

impl Function {
    /// An interrupt's name is a number on an AVR, so its library or its file tells more.
    fn label(self) -> String {
        if !self.name.starts_with("__vector_") {
            return plain(&self.name);
        }
        let library = self.file.split_once("/libraries/").map(|(_, file)| file);
        let label = match library {
            Some(file) => file.split('/').next(),
            None => self.file.rsplit('/').next().filter(|file| !file.is_empty()),
        };
        label.unwrap_or(&self.name).to_string()
    }

    /// Whether its source is in the folder `sketch`, and not in a `libraries` folder there. Code
    /// elsewhere in it, such as `src/MyLib`, is the sketch's own.
    fn is_of(&self, sketch: &str) -> bool {
        (self.file.strip_prefix(sketch))
            .is_some_and(|file| file.split('/').all(|folder| folder != "libraries"))
    }

    /// Whether it is the entry of an interrupt: an AVR vector, or FreeRTOS's on Xtensa.
    fn is_interrupt(&self) -> bool {
        (["__vector_", "_xt_", "_frxt_int"].iter()).any(|start| self.name.starts_with(start))
    }

    /// Whether it waits for time to pass, or runs while no task has work.
    fn waits(&self) -> bool {
        const WAITS: [&str; 5] = [
            "delay",
            "delayMicroseconds",
            "vTaskDelay",
            "prvIdleTask",
            "esp_vApplicationIdleHook",
        ];
        WAITS.contains(&&*self.name)
    }
}

/// Code the build did not make and its ELF does not name.
const ROM: &str = "ROM or bootloader";
/// How far past its start a function in the chip's ROM may reach, where the ELF gives its start
/// alone.
const ROM_LEN: u32 = 1024;

type Bytes<'a> = EndianSlice<'a, LittleEndian>;

/// The line of what is around a function in the source, and the classes it is in, such as
/// `Ring<16>::`.
type Around = (Option<u64>, String);

/// The name a line prints, and the one that tells it from another of that name.
type Line = (String, String);

/// The functions of an ELF, by address.
struct Names<'a> {
    lines: addr2line::Context<Bytes<'a>>,
    /// Each function's address and name, by address.
    symbols: Vec<(u32, &'a str)>,
    /// What is around each function of the sketch looked up, by its entry in the debug info.
    classes: RefCell<BTreeMap<usize, Option<Around>>>,
    /// Its largest section of code.
    code: &'a [u8],
}

impl<'a> Names<'a> {
    fn read(elf: &'a [u8]) -> Option<Names<'a>> {
        let file = ElfFile32::<object::LittleEndian>::parse(elf).ok()?;
        let code = || file.sections().filter(|s| s.kind() == SectionKind::Text);
        let in_code = |at: u32| {
            let holds = |start: u64, size: u64| (start..start + size).contains(&u64::from(at));
            code().any(|s| holds(s.address(), s.size()))
        };
        let mut symbols: Vec<(u32, bool, &str)> = Vec::new();
        for symbol in file.symbols() {
            let (at, name) = (symbol.address() as u32, symbol.name().unwrap_or_default());
            match symbol.kind() {
                _ if name.is_empty() || name.starts_with(['.', '$']) => {}
                SymbolKind::Text => symbols.push((at, false, name)),
                // A function in the ROM, which the linker only places.
                _ if symbol.section_index().is_none() && !in_code(at) => {
                    symbols.extend([(at, true, name), (at.saturating_add(ROM_LEN), true, ROM)]);
                }
                // A function in assembly.
                SymbolKind::Unknown | SymbolKind::Label if symbol.section_index().is_some() => {
                    symbols.push((at, true, name));
                }
                _ => {}
            }
        }
        symbols.sort();
        symbols.dedup_by_key(|symbol| symbol.0);
        let symbols = (symbols
            .into_iter()
            .map(|(at, _, name)| (at, source_name(name))))
        .collect();
        let largest = code().max_by_key(|s| s.size())?;
        let section = |id: gimli::SectionId| {
            let data = (file.section_by_name(id.name())).and_then(|s| s.data().ok());
            Ok::<_, gimli::Error>(EndianSlice::new(data.unwrap_or_default(), LittleEndian))
        };
        Some(Names {
            lines: addr2line::Context::from_dwarf(Dwarf::load(section).ok()?).ok()?,
            symbols,
            classes: RefCell::default(),
            code: largest.data().ok().filter(|code| !code.is_empty())?,
        })
    }

    /// The addresses of symbol `k`, and its name.
    fn symbol(&self, k: usize) -> (Range<u32>, &str) {
        let (at, name) = self.symbols[k];
        let end = self.symbols.get(k + 1).map_or(at + 1, |next| next.0);
        (at..end, name)
    }

    /// The index of the symbol whose code holds `pc`.
    fn symbol_at(&self, pc: u32) -> Option<usize> {
        (self.symbols.partition_point(|&(at, _)| at <= pc)).checked_sub(1)
    }

    /// The functions at `pc`, those folded into others first.
    fn at(&self, pc: u32) -> Vec<Function> {
        let mut found = Vec::new();
        if let Ok(mut frames) = self.lines.find_frames(u64::from(pc)).skip_all_loads() {
            while let Ok(Some(frame)) = frames.next() {
                if let Some(name) = frame.function.as_ref().and_then(|f| f.raw_name().ok()) {
                    let file = frame.location.and_then(|at| at.file).unwrap_or_default();
                    found.push(Function {
                        name: source_name(&name).to_string(),
                        file: file.replace('\\', "/"),
                        entry: frame.dw_die_offset.map(|entry| (pc, entry)),
                    });
                }
            }
        }
        if found.is_empty() {
            found.extend(self.symbol_at(pc).map(|k| Function {
                name: self.symbols[k].1.to_string(),
                file: String::new(),
                entry: None,
            }));
        }
        found
    }

    /// The folder the sketch is in: that of the file with `setup` and `loop`, and of `app_main`
    /// where no file has them. A compiler may fold `loop` into `main`.
    fn sketch(&self) -> Option<String> {
        let folder = |wanted: &[&str]| {
            (0..self.symbols.len())
                .map(|k| self.symbol(k))
                .filter(|(_, name)| *name == "main" || wanted.contains(name))
                .flat_map(|(code, _)| code.step_by(2))
                .flat_map(|pc| self.at(pc))
                .filter(|function| wanted.contains(&&*function.name))
                .find_map(|function| Some(function.file.rsplit_once('/')?.0.to_string() + "/"))
        };
        folder(&["setup", "loop", "_Z5setupv", "_Z4loopv"]).or_else(|| folder(&["app_main"]))
    }

    /// The functions `place` is inside of, innermost first, up to an interrupt's own.
    fn chain(&self, place: &Place) -> Vec<Function> {
        let mut chain = self.at(place.pc);
        let (mut pc, mut callers) = (place.pc, &place.callers[..]);
        while !callers.is_empty() && !chain.last().is_some_and(Function::is_interrupt) {
            let here = self.symbol_at(pc).map(|k| self.symbols[k].0);
            // A function that ends in a jump to another left no call to that one, so then the
            // nearest call stands.
            let k = (callers.iter())
                .position(|caller| caller.called.is_none() || caller.called == here)
                .unwrap_or(0);
            // The call is just before where it returns to.
            pc = callers[k].returns - 1;
            chain.extend(self.at(pc));
            callers = &callers[k + 1..];
        }
        chain
    }

    /// A function of the sketch by the debug info, which every compiler writes alike: its name in
    /// its classes, and with where it is declared. A lambda has no name, so its place is one.
    fn own(&self, function: &Function) -> Option<Line> {
        let (pc, mut entry) = function.entry?;
        let unit = self.lines.find_dwarf_and_unit(u64::from(pc));
        let unit = unit.skip_all_loads()?;
        let (mut line, mut name) = (None, None);
        // A copy folded into a caller refers to its function, and that to what its class declares.
        for _ in 0..4 {
            let read = unit.entry(entry).ok()?;
            line = line.or(read.attr_value(gimli::DW_AT_decl_line));
            name = name.or(read.attr_value(gimli::DW_AT_name));
            let origin = read.attr_value(gimli::DW_AT_abstract_origin);
            match origin.or(read.attr_value(gimli::DW_AT_specification)) {
                Some(AttributeValue::UnitRef(origin)) => entry = origin,
                _ => break,
            }
        }
        let key = entry.to_debug_info_offset(&unit.header)?.0;
        let mut classes = self.classes.borrow_mut();
        let around = classes.entry(key).or_insert_with(|| around(&unit, entry));
        let (class_line, classes) = around.as_ref()?;
        let name = unit.attr_string(name?).ok()?.to_string_lossy();
        let (symbol, name) = (name.starts_with("_Z"), plain(source_name(&name)));
        let line = line.and_then(|line| line.udata_value());
        let file = function.file.rsplit('/').next()?;
        let bare = ["operator()", "_FUN"]
            .iter()
            .any(|bare| name.starts_with(bare));
        if line.is_none() && bare || name.contains("{lambda(") {
            let name = format!("lambda at {file}:{}", (*class_line)?);
            return Some((name.clone(), name));
        }
        let name = if symbol {
            name
        } else {
            format!("{classes}{name}")
        };
        let line = line.or(*class_line)?;
        Some((name.clone(), format!("{name} at {file}:{line}")))
    }

    /// The line `place` counts for, and the part of it.
    fn line(&self, sketch: &str, place: &Place) -> (Line, String) {
        let line = |name: &str| (name.to_string(), name.to_string());
        if place.doing == Doing::StartsUp {
            return (line("starting up"), "itself".to_string());
        }
        let mut chain = self.chain(place);
        let own = chain.iter().position(|f| f.is_of(sketch));
        let (name, within) = if place.doing == Doing::Sleeps {
            ("waiting", Some("asleep".to_string()))
        } else if let Some(k) = chain[..own.unwrap_or(chain.len())]
            .iter()
            .position(Function::waits)
        {
            ("waiting", Some(chain.swap_remove(k).name))
        } else if let Some(k) = own {
            let own = chain.remove(k);
            let called = k.checked_sub(1).map(|k| chain.swap_remove(k).label());
            let name = self.own(&own).unwrap_or_else(|| line(&plain(&own.name)));
            return (name, called.unwrap_or_else(|| "itself".to_string()));
        } else if chain.last().is_some_and(Function::is_interrupt) {
            ("interrupts", chain.pop().map(Function::label))
        } else {
            // The function the CPU started in, or its task.
            let root = chain.into_iter().rfind(|f| f.name != ROM);
            ("the rest", root.map(Function::label))
        };
        (line(name), within.unwrap_or_else(|| ROM.to_string()))
    }
}

/// What is around `entry` of `unit`.
fn around(unit: &gimli::UnitRef<Bytes>, entry: UnitOffset) -> Option<Around> {
    let mut around: Vec<Around> = Vec::new();
    let mut entries = unit.entries();
    while let Ok(Some(read)) = entries.next_dfs() {
        around.truncate(usize::try_from(read.depth()).ok()?);
        if read.offset() == entry {
            let line = around.last()?.0;
            return Some((line, around.into_iter().map(|(_, class)| class).collect()));
        }
        let class = match read.tag() {
            gimli::DW_TAG_class_type | gimli::DW_TAG_structure_type | gimli::DW_TAG_namespace => {
                let name = read.attr_value(gimli::DW_AT_name);
                let name = name.and_then(|name| unit.attr_string(name).ok());
                name.map(|name| name.to_string_lossy().into_owned() + "::")
            }
            _ => None,
        };
        let line = read.attr_value(gimli::DW_AT_decl_line);
        let line = line.and_then(|line| line.udata_value());
        around.push((line, class.unwrap_or_default()));
    }
    None
}

/// A C++ symbol as the source writes it, such as `Adafruit_GFX::fillCircle`, with no arguments.
/// Any other name stays.
fn plain(name: &str) -> String {
    let options = DemangleOptions::new().no_return_type().no_params();
    let symbol = Symbol::new(name).ok();
    let read = symbol.and_then(|symbol| symbol.demangle_with_options(&options).ok());
    let read = read.unwrap_or_else(|| name.to_string());
    read.trim_end_matches(" const").to_string()
}

/// A name without the `.part.3`, or `$part$3`, a compiler adds.
fn source_name(name: &str) -> &str {
    name.split(['.', '$']).next().unwrap_or(name)
}

/// Where the time of each CPU of `board` went.
fn time_of(board: &str, names: &Names, sketch: &str, places: &Places) -> Vec<ChipTime> {
    let two = places.keys().any(|place| place.cpu > 0);
    let mut cpus: BTreeMap<u8, BTreeMap<Line, BTreeMap<String, u64>>> = BTreeMap::new();
    for (place, count) in places {
        let (line, within) = names.line(sketch, place);
        let lines = cpus.entry(place.cpu).or_default();
        *lines.entry(line).or_default().entry(within).or_default() += count;
    }
    (cpus.into_iter())
        .map(|(cpu, lines)| {
            let all: u64 = lines.values().flat_map(BTreeMap::values).sum();
            let names: Vec<String> = lines.keys().map(|(name, _)| name.clone()).collect();
            let lines = lines.into_iter().map(|((name, whole), parts)| {
                let same = names.iter().filter(|other| **other == name).count();
                (if same > 1 { whole } else { name }, parts)
            });
            let share = |name, count: u64, within| Share {
                name,
                share: count as f64 / all as f64,
                within,
            };
            ChipTime {
                cpu: match two {
                    true => format!("{board}, core {cpu}"),
                    false => board.to_string(),
                },
                unnamed: None,
                shares: largest_first(lines.map(|(name, parts)| {
                    let count = parts.values().sum();
                    let parts = parts
                        .into_iter()
                        .map(|(name, n)| share(name, n, Vec::new()));
                    share(name, count, largest_first(parts))
                })),
            }
        })
        .collect()
}

fn largest_first(shares: impl Iterator<Item = Share>) -> Vec<Share> {
    let mut shares: Vec<Share> = shares.collect();
    shares.sort_by(|a, b| b.share.total_cmp(&a.share));
    shares
}

/// The lists as `step` prints them.
pub(super) fn text(times: &[ChipTime]) -> String {
    let mut out = Vec::new();
    let percent = |share: f64| format!("{:.0}%", share * 100.0);
    for time in times {
        if let Some(why) = &time.unnamed {
            out.push(format!("  chip time of {}: {why}", time.cpu));
            continue;
        }
        out.push(format!(
            "  chip time of {}, each function of the sketch with the library calls it makes:",
            time.cpu
        ));
        let shown = (time.shares.iter().take(LINES))
            .take_while(|line| line.share >= LEAST)
            .count();
        let (lines, more) = time.shares.split_at(shown);
        for line in lines {
            let parts = line
                .within
                .iter()
                .take(3)
                .filter(|part| part.share >= LEAST);
            let parts: Vec<String> = parts
                .map(|part| format!("{} {}", part.name, percent(part.share)))
                .collect();
            // A line that is all its own needs no parts.
            let parts = match &parts[..] {
                [] => String::new(),
                [one] if one.starts_with("itself ") || one.starts_with("asleep ") => String::new(),
                _ => format!(" ({})", parts.join(", ")),
            };
            out.push(format!(
                "    {:>4}  {}{parts}",
                percent(line.share),
                line.name
            ));
        }
        if !more.is_empty() {
            let share = more.iter().map(|line| line.share).sum();
            let count = more.len();
            out.push(format!(
                "    {:>4}  {count} more, which `--json` lists",
                percent(share)
            ));
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_symbol_reads_as_the_source_writes_it() {
        for (symbol, name) in [
            ("_Z8drawBallv", "drawBall"),
            ("_Z7setMode4Mode", "setMode"),
            ("_ZN4RingILi16EE4pushEi", "Ring<16>::push"),
            ("_ZNK6String6lengthEv", "String::length"),
            (
                "_ZN16Adafruit_SSD13069drawPixelEiij.part.9",
                "Adafruit_SSD1306::drawPixel",
            ),
            ("_ZN4KnobclEi$isra$0", "Knob::operator()"),
            ("__vector_24", "__vector_24"),
        ] {
            assert_eq!(plain(source_name(symbol)), name);
        }
    }

    #[test]
    fn a_library_in_the_sketch_folder_is_not_the_sketch() {
        let is_of_sketch = |file: &str| {
            let function = Function {
                name: String::new(),
                file: format!("/sketch/{file}"),
                entry: None,
            };
            function.is_of("/sketch/")
        };
        assert!(!is_of_sketch("libraries/TopLib/TopLib.h"));
        assert!(!is_of_sketch("src/libraries/Deep/Deep.cpp"));
        assert!(is_of_sketch("src/MyLib/MyLib.cpp"));
    }

    /// A return address an older call left on the stack never joins the chain, and an
    /// interrupt's calls end at it.
    #[test]
    fn a_chain_leaves_out_a_stale_return_address() {
        let none = |_| Ok::<_, gimli::Error>(EndianSlice::new(&[], LittleEndian));
        let symbols = [
            (0, "main"),
            (100, "draw"),
            (200, "pixel"),
            (300, "__vector_16"),
        ];
        let names = Names {
            lines: addr2line::Context::from_dwarf(Dwarf::load(none).unwrap()).unwrap(),
            symbols: symbols.into(),
            classes: RefCell::default(),
            code: &[],
        };
        let caller = |returns, called| orbe_mcu::Caller { returns, called };
        let chain = |pc| {
            let place = Place {
                cpu: 0,
                doing: Doing::Runs,
                pc,
                callers: vec![
                    caller(310, Some(100)),
                    caller(120, Some(200)),
                    caller(40, Some(100)),
                ],
            };
            let chain = names.chain(&place).into_iter();
            chain.map(|function| function.name).collect::<Vec<_>>()
        };
        assert_eq!(chain(210), ["pixel", "draw", "main"]);
        assert_eq!(chain(310), ["__vector_16"]);
    }
}
