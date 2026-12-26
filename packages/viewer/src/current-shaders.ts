// The shaders of the current's light and of its arrows. The light is a ribbon along the line the
// current takes that always faces the eye. It lies in the scene, so what stands in front covers it.
// How bright it is comes from one texture with a texel per link, which the page fills each frame:
// how strong the current is and how much of its light shows, each from 0 to 1.

import { WIRE_RADIUS_MM } from "./wire-mesh";

const COMMON = `
uniform float uHigh;
/** Pixels of the picture in one CSS px. */
uniform float uDense;
/** CSS px in a millimetre at a point the camera sees. The top view draws with no perspective. */
bool deep() { return projectionMatrix[2][3] != 0.0; }
float pxPerMm(vec3 at) { return projectionMatrix[1][1] * uHigh * 0.5 / uDense / (deep() ? max(-at.z, 1.0) : 1.0); }
vec3 eyeFrom(vec3 at) { return deep() ? normalize(-at) : vec3(0.0, 0.0, 1.0); }
/** Where \`at\` lands, with the depth of a point \`nearer\` mm closer to the eye. So a line that
 * lies this far under a surface still shows, and one further behind does not. */
vec4 placed(vec3 at, float nearer) {
  vec4 here = projectionMatrix * vec4(at, 1.0);
  vec4 near_ = projectionMatrix * vec4(at + eyeFrom(at) * nearer, 1.0);
  here.z = near_.z / near_.w * here.w;
  return here;
}`;

/** PASS is 0 for the trace under a surface and 1 for the light. The light is brightest along its
 * core and fades beside it. On a wire the core is the wire itself, which covers it, so the light
 * lies on the wire's two edges and the wire keeps its colour. On a strip it is a thin line. */
export const LIGHT_VERTEX = `
attribute vec3 aWay;
/** Which side of the line, and which way past its end, each -1, 0 or 1. */
attribute vec2 aSide;
attribute float aLink;
attribute float aKind;
attribute float aHeld;
uniform sampler2D uFlow;
uniform float uLinks;
uniform vec2 uBeside;
varying vec2 vSide;
varying float vCore;
varying float vShow;
varying float vWire;
${COMMON}
void main() {
  vec2 flow = texture2D(uFlow, vec2((aLink + 0.5) / uLinks, 0.5)).xy;
  // 0 for a leg, 1 for a strip and 2 for a wire.
  float strip = aKind == 1.0 ? 1.0 : 0.0;
  vWire = aKind == 2.0 ? 1.0 : 0.0;
  vShow = flow.y;
#if PASS == 0
  // On a wire that shows there is nothing to see through, only in its two black ends.
  vShow *= aHeld;
#else
  vShow *= 1.0 - aHeld * vWire;
#endif
  if (vShow < 0.02) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  vec3 middle = (modelViewMatrix * vec4(position, 1.0)).xyz;
  float px = pxPerMm(middle);
  float more = flow.x * flow.x;
  float core = max(0.2 + 0.2 * more, (0.55 + 0.35 * flow.x) / px);
#if PASS == 0
  float radius = core;
#else
  core = mix(core, ${WIRE_RADIUS_MM.toFixed(2)}, vWire);
  // A leg shows its thin line alone.
  float radius = core + max(uBeside.x * (0.45 + 1.3 * more), uBeside.y * (0.45 + flow.x) / px) * max(strip, vWire);
#endif
  vCore = core / radius;
  vSide = aSide;
  vec3 way = (modelViewMatrix * vec4(aWay, 0.0)).xyz;
  vec3 side = cross(way, eyeFrom(middle));
  side = length(side) < 0.001 ? vec3(1.0, 0.0, 0.0) : normalize(side);
  vec3 at = middle + (side * aSide.x + way * aSide.y) * radius;
#if PASS == 0
  gl_Position = placed(at, mix(3.0, 2.0, vWire) + 0.15);
#else
  // As deep as the middle of its line, so the wire covers the light behind it, and so does the
  // wire beside it.
  gl_Position = placed(at, 0.0);
  vec4 flat_ = placed(middle, 0.9 - 0.9 * vWire);
  gl_Position.z = flat_.z / flat_.w * gl_Position.w;
#endif
}`;

export const LIGHT_FRAGMENT = `
varying vec2 vSide;
varying float vCore;
varying float vShow;
varying float vWire;
uniform vec3 uInk;
uniform vec3 uGlow;
uniform float uShow;
void main() {
  float out_ = length(vSide);
  if (out_ > 1.0) discard;
#if PASS == 0
  gl_FragColor = vec4(uInk, vShow * mix(0.62, 0.36, vWire));
#else
  // From the edge of the core, at 0, to the end of the light, at 1.
  float beside = clamp((out_ - vCore) / max(1.0 - vCore, 0.001), 0.0, 1.0);
  float soft = pow(1.0 - beside, 1.6);
  gl_FragColor = vec4(mix(mix(uInk, uGlow, smoothstep(0.0, 0.3, beside)), uGlow, vWire), soft * uShow * vShow);
#endif
  #include <colorspace_fragment>
}`;

/** Small solids along the line, a cone or a ball each, sized in mm and never too small to see. */
export const SOLID_VERTEX = `
attribute vec3 aAt;
attribute vec3 aWay;
attribute vec2 aSize;
uniform float uLeast;
uniform float uMore;
uniform float uReach;
varying vec3 vNormal_;
${COMMON}
void main() {
  vec3 middle = (modelViewMatrix * vec4(aAt, 1.0)).xyz;
  float px = pxPerMm(middle);
  float size = aSize.x * max(1.0, uLeast / px) * aSize.y;
  vec3 up = abs(aWay.y) > 0.9 ? vec3(1.0, 0.0, 0.0) : vec3(0.0, 1.0, 0.0);
  vec3 one = normalize(cross(up, aWay));
  vec3 two = cross(one, aWay);
  vec3 out_ = one * normal.x + aWay * normal.y + two * normal.z;
  vec3 at = (one * position.x + aWay * position.y + two * position.z) * size + out_ * uMore / px;
  vNormal_ = normalize((modelViewMatrix * vec4(out_, 0.0)).xyz);
  gl_Position = placed(middle + (modelViewMatrix * vec4(at, 0.0)).xyz, uReach + 0.15);
}`;

export const SOLID_FRAGMENT = `
varying vec3 vNormal_;
uniform vec3 uInk;
uniform float uShow;
uniform float uFlat;
void main() {
  float light = mix(0.74 + 0.3 * max(dot(normalize(vNormal_), normalize(vec3(0.25, 0.8, 0.55))), 0.0), 1.0, uFlat);
  gl_FragColor = vec4(uInk * light, uShow);
  #include <colorspace_fragment>
}`;
