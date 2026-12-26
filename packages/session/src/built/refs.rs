//! Refs as the CLI writes them, worked out from a scene's view alone.

use std::collections::BTreeMap;

use orbe_scene::{Instance, PartData, View};

/// The ref of the instance or pin at `path`, such as `@nano.D13`.
pub(crate) fn ref_of(path: &[String]) -> String {
    format!("@{}", path.join("."))
}

/// The instance at `path` from the scene's top, with its part.
pub(crate) fn instance_at<'v>(
    view: &'v View,
    path: &[String],
) -> Option<(&'v Instance, &'v PartData)> {
    let mut list = &view.instances;
    let mut found = None;
    for name in path {
        let instance = list.iter().find(|item| &item.name == name)?;
        list = &instance.children;
        found = Some(instance);
    }
    let instance = found?;
    Some((instance, view.parts.get(&instance.part)?))
}

/// A lead of the instance at `path`, which a pin ref reaches.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LeadAt {
    pub(crate) path: Vec<String>,
    pub(crate) lead: u64,
}

/// `map`'s entries in the order JavaScript's `Object.entries` walks an object parsed from it:
/// keys that read as array indexes first, from the smallest, then the rest as written.
fn js_entries<V>(map: &BTreeMap<String, V>) -> Vec<(&String, &V)> {
    let index = |key: &str| -> Option<u32> {
        let canonical =
            key == "0" || (!key.starts_with('0') && key.bytes().all(|b| b.is_ascii_digit()));
        if !canonical || key.is_empty() {
            return None;
        }
        key.parse::<u32>().ok().filter(|&n| n < u32::MAX)
    };
    let mut indexed: Vec<(u32, (&String, &V))> = map
        .iter()
        .filter_map(|(key, value)| Some((index(key)?, (key, value))))
        .collect();
    indexed.sort_by_key(|(n, _)| *n);
    let mut out: Vec<(&String, &V)> = indexed.into_iter().map(|(_, entry)| entry).collect();
    out.extend(map.iter().filter(|(key, _)| index(key).is_none()));
    out
}

/// Every lead a pin ref such as `nano.D13` reaches, through labels to any depth. A label on two
/// header pins, or a switch pin on two legs, gives more than one.
pub(crate) fn leads_of(view: &View, pin_ref: &str) -> Vec<LeadAt> {
    let mut segments: Vec<String> = pin_ref
        .strip_prefix('@')
        .unwrap_or(pin_ref)
        .split('.')
        .map(String::from)
        .collect();
    let Some(pin) = segments.pop() else {
        return Vec::new();
    };
    let Some((_, part)) = instance_at(view, &segments) else {
        return Vec::new();
    };
    if let Some(leads) = part.leads.get(&pin) {
        return leads
            .iter()
            .map(|&lead| LeadAt {
                path: segments.clone(),
                lead,
            })
            .collect();
    }
    part.labels
        .get(&pin)
        .into_iter()
        .flatten()
        .flat_map(|inner| leads_of(view, &format!("{}.{inner}", segments.join("."))))
        .collect()
}

/// Every pin with leads that a pin ref such as `nano.GND` names, through labels to any depth.
pub(crate) fn pins_of(view: &View, pin_ref: &str) -> Vec<String> {
    let Some((path, pin)) = pin_ref.trim_start_matches('@').rsplit_once('.') else {
        return Vec::new();
    };
    let segments: Vec<String> = path.split('.').map(String::from).collect();
    let Some((_, part)) = instance_at(view, &segments) else {
        return Vec::new();
    };
    match part.labels.get(pin) {
        Some(inner) => (inner.iter())
            .flat_map(|inner| pins_of(view, &format!("{path}.{inner}")))
            .collect(),
        None => vec![format!("{path}.{pin}")],
    }
}

/// The ref a person sees for a lead, the outermost label that reaches it, such as `@nano.D13`
/// for lead 1 of `nano.j2`, else the pin itself, such as `@led1.anode`.
pub(crate) fn lead_ref(view: &View, at: &LeadAt) -> Option<String> {
    let (_, part) = instance_at(view, &at.path)?;
    let pin = js_entries(&part.leads)
        .into_iter()
        .find(|(_, leads)| leads.contains(&at.lead))?
        .0;
    let mut path = at.path.clone();
    let mut name = pin.clone();
    while let Some(role) = path.last().cloned() {
        let above = &path[..path.len() - 1];
        let Some((_, parent)) = instance_at(view, above) else {
            break;
        };
        let inner = format!("{role}.{name}");
        let Some(label) = js_entries(&parent.labels)
            .into_iter()
            .find(|(_, pins)| pins.contains(&inner))
        else {
            break;
        };
        name.clone_from(label.0);
        path.pop();
    }
    path.push(name);
    Some(ref_of(&path))
}
