//! `scene.no_supply`: a chip that runs firmware whose supply pins reach no source. The engine
//! finds the chips from its model kinds. This names each one and the inputs that would feed it.

use std::collections::BTreeMap;

use super::{Circuit, ROOT};
use crate::diagnostic::Code;
use crate::model::MateAs;

/// A chip that runs firmware and has no supply, as refs a scene can wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoSupply {
    /// The chip, as `nano.mcu`.
    pub chip: String,
    /// A pin on the chip's own supply net, as `nano.5V`: the scene part's pin when it has one
    /// there, or else the chip's.
    pub feed: String,
    /// The scene part's pin on the ground net, as `nano.GND`, when it has one.
    pub ground: Option<String>,
}

/// `a`, `a or b`, or `a, b or c`.
fn or_list(items: &[String]) -> String {
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => items.join(""),
    }
}

impl Circuit<'_> {
    /// Pushes `scene.no_supply` for each chip that runs firmware whose supply pins
    /// reach no source, and gives each as a [`NoSupply`].
    pub(super) fn check_supply(
        &mut self,
        nets: &BTreeMap<usize, String>,
        netlist: &super::Netlist,
    ) -> Vec<NoSupply> {
        let engine = orbe_engine::netlist::parse_with(netlist.json.as_bytes(), &netlist.blobs)
            .expect("the engine read this netlist when it checked");
        let found = orbe_engine::unsupplied_chips(&engine);
        if found.is_empty() {
            return Vec::new();
        }
        let roots: BTreeMap<&str, usize> = nets
            .iter()
            .map(|(root, name)| (name.as_str(), *root))
            .collect();
        let pin_root: Vec<usize> = (0..self.pins.len()).map(|key| self.find(key)).collect();
        let root_of = |net| roots.get(engine.net_name(net).as_str()).copied();
        let ground_root = engine
            .nets()
            .find(|(id, _)| id.is_ground())
            .and_then(|(id, _)| root_of(id));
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
        let mut unsupplied = Vec::new();
        for chip in found {
            let flat = engine.part(chip.part).name.as_str();
            let Some(inst) = self.inst_of(flat) else {
                continue;
            };
            let top_name = self.insts[inst].path[0].clone();
            let top = self.insts[ROOT].children[&top_name];
            let shown = self.insts[inst].dotted();
            let feeds: Vec<usize> = chip.feeds.iter().filter_map(|&net| root_of(net)).collect();

            // The scene part's own pins and the sockets inside it, nearest net first.
            let mut inputs: Vec<String> = Vec::new();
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
                    if matches!(mate.as_, MateAs::Socket) {
                        let socket =
                            format!("the {} socket `{}`", mate.kind, self.insts[owner].dotted());
                        if !here.contains(&socket) {
                            here.push(socket);
                        }
                    }
                }
                for input in here {
                    if !inputs.contains(&input) {
                        inputs.push(input);
                    }
                }
            }

            let ground = ground_root.and_then(|root| {
                pins_on(top, root)
                    .first()
                    .map(|pin| format!("{top_name}.{pin}"))
            });
            let minus = match &ground {
                Some(pin) => format!("`{pin}`"),
                None => "the scene's ground".to_string(),
            };
            let pins: Vec<String> = chip.pins.iter().map(|pin| format!("`{pin}`")).collect();
            let pins = or_list(&pins);
            let hint = if inputs.is_empty() {
                format!(
                    "wire the + of a battery or supply that suits `{shown}` to its {pins}, and its - to {minus}"
                )
            } else {
                let one = if inputs.len() == 1 {
                    "it"
                } else {
                    "one of them"
                };
                format!(
                    "feed {}: wire the + of a battery or supply that suits that input to {one}, and its - to {minus}",
                    or_list(&inputs)
                )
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
            self.out.push(
                Code::NoSupply,
                span,
                format!("`{shown}` has no supply: no source reaches its {pins}"),
                hint,
            );

            let feed = feeds.first().and_then(|&root| {
                let on_top = pins_on(top, root)
                    .first()
                    .map(|pin| format!("{top_name}.{pin}"));
                on_top.or_else(|| {
                    pins_on(inst, root)
                        .first()
                        .map(|pin| format!("{shown}.{pin}"))
                })
            });
            if let Some(feed) = feed {
                unsupplied.push(NoSupply {
                    chip: shown,
                    feed,
                    ground,
                });
            }
        }
        unsupplied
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
