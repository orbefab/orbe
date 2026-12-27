//! `scene.no_supply`: a chip that runs firmware whose supply pins reach no source. The engine
//! finds the chips from its model kinds. This names each one and the inputs that would feed it.
//! It is a warning: the scene runs, and the chip stays off as an unpowered chip does. A user
//! who forgot to power the board learns it from the warning, and one who runs a board with no
//! supply on purpose can.
//!
//! The message reads as ``` `nano.mcu` has no supply: no source reaches its `VCC` or `AVCC`, so
//! it stays off and its firmware will not run ```, and the hint as ``` mate a `usb-cable-mini-b`
//! into `nano.usb`, or feed `nano.5V` or `nano.VIN`: wire the + of a battery or supply that suits
//! that input to one of them, and its - to `nano.GND` ```. The hint's inputs are the scene part's
//! own pins and the sockets inside it, a socket being a part inside it that declares `mate` as a
//! socket. A socket that names its usual `plug` is offered first, as that cable mated into it,
//! and any other socket by its kind among the inputs. The list stops at a resistor over 10 ohm,
//! a pull-up rather than an input, and at a net that holds another pin of a chip that runs
//! firmware, such as `RESET`.

use std::collections::BTreeMap;

use super::{Circuit, ROOT};
use crate::diagnostic::{Code, Findings};
use crate::model::MateAs;

/// `a`, `a or b`, or `a, b or c`.
fn or_list(items: &[String]) -> String {
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => items.join(""),
    }
}

impl Circuit<'_> {
    /// Pushes a `scene.no_supply` warning to `warnings` for each chip that runs firmware whose
    /// supply pins reach no source.
    pub(super) fn check_supply(
        &mut self,
        nets: &BTreeMap<usize, String>,
        engine: &orbe_engine::netlist::Netlist,
        warnings: &mut Findings,
    ) {
        let found = orbe_engine::unsupplied_chips(engine);
        if found.is_empty() {
            return;
        }
        let roots: BTreeMap<&str, usize> = nets
            .iter()
            .map(|(root, name)| (name.as_str(), *root))
            .collect();
        let pin_root: Vec<usize> = (0..self.pins.len()).map(|key| self.find(key)).collect();
        let root_of = |net| roots.get(engine.net_name(net).as_str()).copied();
        // Each circuit's ground, all on one net of the engine's.
        let ground = (engine.nets()).find_map(|(id, name)| id.is_ground().then(|| name.as_str()));
        let grounds: Vec<usize> = (nets.iter())
            .filter(|(_, name)| Some(name.as_str()) == ground)
            .map(|(root, _)| *root)
            .collect();
        // The pins of `owner` on the net `root`, by name.
        let pins_on = |owner: usize, root: usize| -> Vec<&str> {
            let mut names: Vec<&str> = (0..self.pins.len())
                .filter(|&key| self.pins[key].inst == owner && pin_root[key] == root)
                .map(|key| self.pins[key].name.as_str())
                .collect();
            names.sort_unstable();
            names.dedup();
            names
        };
        for chip in found {
            let flat = engine.part(chip.part).name.as_str();
            let Some(inst) = self.inst_of(flat) else {
                continue;
            };
            let top_name = self.insts[inst].path[0].clone();
            let top = self.insts[ROOT].children[&top_name];
            let shown = self.insts[inst].dotted();
            let feeds: Vec<usize> = chip.feeds.iter().filter_map(|&net| root_of(net)).collect();

            // The scene part's own pins and the sockets inside it, nearest net first. A socket
            // that names its usual plug goes to `plugs`, by that plug, since a cable mates there.
            let mut inputs: Vec<String> = Vec::new();
            let mut plugs: Vec<(String, Vec<String>)> = Vec::new();
            for &root in &feeds {
                let mut here: Vec<String> = pins_on(top, root)
                    .into_iter()
                    .map(|pin| format!("`{top_name}.{pin}`"))
                    .collect();
                for (pin, &pin_net) in self.pins.iter().zip(&pin_root) {
                    let owner = pin.inst;
                    if pin_net != root || !self.inside(owner, top) {
                        continue;
                    }
                    let Some(mate) = self.part(owner).and_then(|part| part.mate.as_ref()) else {
                        continue;
                    };
                    if !matches!(mate.as_, MateAs::Socket) {
                        continue;
                    }
                    let socket = self.insts[owner].dotted();
                    if let Some(plug) = &mate.plug {
                        let socket = format!("`{socket}`");
                        match plugs.iter_mut().find(|(id, _)| id == plug) {
                            Some((_, sockets)) if sockets.contains(&socket) => {}
                            Some((_, sockets)) => sockets.push(socket),
                            None => plugs.push((plug.clone(), vec![socket])),
                        }
                        continue;
                    }
                    let socket = format!("the {} socket `{socket}`", mate.kind);
                    if !here.contains(&socket) {
                        here.push(socket);
                    }
                }
                for input in here {
                    if !inputs.contains(&input) {
                        inputs.push(input);
                    }
                }
            }

            // A supply pin shorted to ground is no place for the battery's -.
            let ground = grounds.iter().find_map(|&root| {
                let on = pins_on(top, root);
                on.iter()
                    .find(|pin| !chip.pins.contains(pin))
                    .or(on.first())
                    .map(|pin| format!("{top_name}.{pin}"))
            });
            let minus = match &ground {
                Some(pin) => format!("`{pin}`"),
                None => "the scene's ground".to_string(),
            };
            let pins: Vec<String> = chip.pins.iter().map(|pin| format!("`{pin}`")).collect();
            let pins = or_list(&pins);
            let mates: Vec<String> = plugs
                .iter()
                .map(|(plug, sockets)| format!("a `{plug}` into {}", or_list(sockets)))
                .collect();
            let mates = (!mates.is_empty()).then(|| format!("mate {}", or_list(&mates)));
            let hint = match (mates, inputs.is_empty()) {
                (Some(mates), true) => mates,
                (None, true) => format!(
                    "wire the + of a battery or supply that suits `{shown}` to its {pins}, and its - to {minus}"
                ),
                (mates, false) => {
                    let one = if inputs.len() == 1 {
                        "it"
                    } else {
                        "one of them"
                    };
                    let feed = format!(
                        "feed {}: wire the + of a battery or supply that suits that input to {one}, and its - to {minus}",
                        or_list(&inputs)
                    );
                    match mates {
                        Some(mates) => format!("{mates}, or {feed}"),
                        None => feed,
                    }
                }
            };
            let span = self
                .project
                .scene
                .comp
                .parts
                .iter()
                .find(|instance| instance.name == top_name)
                .map(|instance| instance.name_span)
                .expect("a chip sits in a scene part");
            warnings.push_about(
                Code::NoSupply,
                span,
                format!(
                    "`{shown}` has no supply: no source reaches its {pins}, so it stays off and its firmware will not run"
                ),
                hint,
                vec![format!("#{flat}")],
            );
        }
    }

    /// The instance an engine part's flat name belongs to: the deepest one whose flat name is
    /// that name or starts it.
    fn inst_of(&self, flat: &str) -> Option<usize> {
        (1..self.insts.len())
            .filter(|&id| {
                let mine = self.insts[id].flat();
                flat == mine || flat.starts_with(&format!("{mine}__"))
            })
            .max_by_key(|&id| self.insts[id].path.len())
    }

    /// Whether `inst` sits inside `top`, at any depth.
    fn inside(&self, inst: usize, top: usize) -> bool {
        let path = &self.insts[inst].path;
        let top_path = &self.insts[top].path;
        path.len() > top_path.len() && path.starts_with(top_path)
    }
}
