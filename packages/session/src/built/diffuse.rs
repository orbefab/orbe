//! A milky body, such as the band around a knob, a lampshade or the cover of an LED strip, shows
//! the light of the LEDs behind it. The build picks those LEDs by where their light lands, once,
//! with the scene at rest. A viewer then mixes their colours over the body: a point `d` mm from
//! where an LED's light lands shows its colour times `share * exp(-d^2 / (2 * reach^2))`.

use serde::Serialize;

use super::math::{V3, add, cross, dot, normalize, scale, sub};

/// A milky body that shows the light of the LEDs behind it. Positions are in mm in the frame of
/// its instance's group.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltDiffuse {
    /// The index in `instances` of the instance whose body holds the node.
    pub(crate) instance: usize,
    pub(crate) node: String,
    /// The share of an LED's colour the body shows where its light lands, so that every LED at
    /// one colour gives the body that colour where it is brightest.
    pub(crate) share: f64,
    pub(crate) lamps: Vec<BuiltLamp>,
}

/// One LED behind a milky body.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct BuiltLamp {
    /// The index in `instances` of the LED, and its node that glows.
    pub(crate) instance: usize,
    pub(crate) node: String,
    /// The middle of where its light lands on the body.
    #[cfg_attr(test, schemars(schema_with = "super::vec3"))]
    pub(crate) at: V3,
    /// The unit direction its light takes to there.
    #[cfg_attr(test, schemars(schema_with = "super::vec3"))]
    pub(crate) way: V3,
    /// How far from there its light has fallen to 61 percent, in mm: the part's `spread`, and
    /// more the further the LED sits from the body.
    pub(crate) reach: f64,
}

/// An LED as a body sees it.
pub(crate) struct Led {
    pub(crate) instance: usize,
    pub(crate) node: String,
    pub(crate) at: V3,
    /// Its part's own x, y and z. Its light leaves around z.
    pub(crate) axes: [V3; 3],
}

/// The rays that stand for an LED's light.
const RAYS: usize = 64;

/// Unit directions around +z, each for the same share of the light a flat LED gives off, which
/// falls with the cosine of the angle from +z.
fn rays() -> impl Iterator<Item = V3> {
    let golden = std::f64::consts::PI * (3.0 - libm::sqrt(5.0));
    (0..RAYS).map(move |k| {
        let out = (k as f64 + 0.5) / RAYS as f64;
        let (r, turn) = (libm::sqrt(out), k as f64 * golden);
        [
            r * libm::cos(turn),
            r * libm::sin(turn),
            libm::sqrt(1.0 - out),
        ]
    })
}

/// How far from `start` along `ray` it meets `triangle`, on either face.
fn meets(start: V3, ray: V3, [a, b, c]: &[V3; 3]) -> Option<f64> {
    let (ab, ac, to) = (sub(*b, *a), sub(*c, *a), sub(start, *a));
    let (p, q) = (cross(ray, ac), cross(to, ab));
    let det = dot(ab, p);
    let (u, v, far) = (dot(to, p) / det, dot(ray, q) / det, dot(ac, q) / det);
    (det != 0.0 && u >= 0.0 && v >= 0.0 && u + v <= 1.0 && far > 0.0).then_some(far)
}

/// The body of `triangles` with each of `leds` that sends over three fifths of its light into it.
/// An LED beside a body sends it half at most, however tall it is. `None` with no such LED.
pub(crate) fn body(
    instance: usize,
    node: String,
    spread: f64,
    triangles: &[[V3; 3]],
    leds: impl Iterator<Item = Led>,
) -> Option<BuiltDiffuse> {
    let mut lands = Vec::new();
    let lamps: Vec<BuiltLamp> = leds
        .filter_map(|led| {
            let [x, y, z] = led.axes;
            let mut hits: Vec<(f64, V3)> = rays()
                .filter_map(|[a, b, c]| {
                    let ray = add(add(scale(x, a), scale(y, b)), scale(z, c));
                    let far = (triangles.iter())
                        .filter_map(|triangle| meets(led.at, ray, triangle))
                        .min_by(f64::total_cmp)?;
                    Some((far, ray))
                })
                .collect();
            if hits.len() * 5 <= RAYS * 3 {
                return None;
            }
            // The middle distance, since a ray along a long cover lands far away.
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            let far = hits[hits.len() / 2].0;
            let way = normalize(hits.iter().map(|hit| hit.1).fold([0.0; 3], add));
            lands.extend(hits.iter().map(|&(far, ray)| add(led.at, scale(ray, far))));
            Some(BuiltLamp {
                instance: led.instance,
                node: led.node,
                at: add(led.at, scale(way, far)),
                way,
                reach: libm::sqrt(spread * spread + far * far),
            })
        })
        .collect();
    let bell = |point: V3, lamp: &BuiltLamp| {
        let d = sub(point, lamp.at);
        libm::exp(-dot(d, d) / (2.0 * lamp.reach * lamp.reach))
    };
    let most = (lands.iter())
        .map(|&point| lamps.iter().map(|lamp| bell(point, lamp)).sum::<f64>())
        .fold(0.0, f64::max);
    (most > 0.0).then(|| BuiltDiffuse {
        instance,
        node,
        share: 1.0 / most,
        lamps,
    })
}
