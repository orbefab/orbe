// The shaders of the current's styles. Every style is a tube around the line the current takes,
// so what stands in front of it covers it from every angle. The tube's width and pattern come
// from one texture with a texel per link, which the page fills each frame.

/** What each texel of the flow texture holds, two rows by link:
 *  row 0: how strong from 0 to 1, how shown from 0 to 1, which way along the path (1 or -1),
 *         how far the pattern has moved, in mm.
 *  row 1: the room one repeat of the pattern takes, in mm. */
const COMMON = `
uniform sampler2D uFlow;
uniform float uLinks;
uniform float uHigh;
vec4 flowOf(float link) { return texture2D(uFlow, vec2((link + 0.5) / uLinks, 0.25)); }
float gapOf(float link) { return texture2D(uFlow, vec2((link + 0.5) / uLinks, 0.75)).x; }
/** Pixels in a millimetre at a point the camera sees. The top view draws with no perspective. */
bool deep() { return projectionMatrix[2][3] != 0.0; }
float pxPerMm(vec3 at) { return projectionMatrix[1][1] * uHigh * 0.5 / (deep() ? max(-at.z, 1.0) : 1.0); }
vec3 eyeFrom(vec3 at) { return deep() ? normalize(-at) : vec3(0.0, 0.0, 1.0); }
/** Where \`at\` lands, with the depth of a point \`nearer\` mm closer to the eye. So a line that
 * lies this far under a surface still shows, and one further behind does not. */
vec4 placed(vec3 at, float nearer) {
  vec4 here = projectionMatrix * vec4(at, 1.0);
  vec4 near_ = projectionMatrix * vec4(at + eyeFrom(at) * nearer, 1.0);
  here.z = near_.z / near_.w * here.w;
  return here;
}`;

/** The tube. \`uWide\` is its radius in mm at no strength and what full strength adds. */
export const TUBE_VERTEX = `
attribute vec3 aOut;
attribute vec3 aWay;
attribute vec3 aTint;
attribute vec2 aCap;
attribute float aAlong;
attribute float aLink;
attribute float aInside;
attribute float aHeld;
varying float vHeld;
uniform vec2 uWide;
uniform float uLeast;
uniform float uMore;
uniform float uScale;
uniform float uReach;
varying vec3 vNormal_;
varying vec3 vWay;
varying vec3 vEye;
varying vec3 vTint;
varying float vRun;
varying float vStrong;
varying float vShown;
varying float vInside;
varying float vRadius;
varying float vPx;
varying float vGap;
${COMMON}
void main() {
  vec4 flow = flowOf(aLink);
  if (flow.y < 0.02) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  vec3 middle = (modelViewMatrix * vec4(position, 1.0)).xyz;
  vPx = pxPerMm(middle);
  vGap = gapOf(aLink);
  // Rises the way the current goes.
  vRun = aAlong * flow.z - flow.w;
  float radius = max(uWide.x + uWide.y * flow.x * flow.x, uLeast * (0.75 + 0.5 * flow.x) / vPx);
#if STYLE == 3
  float at = fract(vRun / vGap);
  // Its thin end still covers the wire it runs over.
  radius = mix(max(0.56, uLeast * 0.7 / vPx), radius, smoothstep(0.1, 0.88, at) * (1.0 - smoothstep(0.9, 1.0, at)));
#endif
  // Under the surface it runs thinner.
  radius *= mix(1.0, 0.62, aInside) * uScale;
  radius += uMore / vPx;
  vNormal_ = normalize((modelViewMatrix * vec4(aOut + aWay * aCap.y, 0.0)).xyz);
  vWay = (modelViewMatrix * vec4(aWay, 0.0)).xyz;
  vEye = eyeFrom(middle);
  vTint = aTint;
  vStrong = flow.x;
  vShown = flow.y;
  vInside = aInside;
  vHeld = aHeld;
  vRadius = radius;
  vec3 at_ = middle + (modelViewMatrix * vec4(aOut * aCap.x + aWay * aCap.y, 0.0)).xyz * radius;
  gl_Position = placed(at_, uReach * mix(1.0, 1.5, aInside) + 0.15);
}`;

/** STYLE is 1 for light, 2 for stripes, 3 for the path, and 0 for the plain thin line the arrows
 * run along inside a board. PASS is 0 for the trace under a surface, 1 for the tube, 2 for its
 * dark edge and 3 for the glow around it. */
export const TUBE_FRAGMENT = `
varying vec3 vNormal_;
varying vec3 vWay;
varying vec3 vEye;
varying vec3 vTint;
varying float vRun;
varying float vStrong;
varying float vShown;
varying float vInside;
varying float vHeld;
varying float vRadius;
varying float vPx;
varying float vGap;
uniform vec3 uInk;
uniform vec3 uHot;
uniform vec3 uRim;
uniform float uShow;

void main() {
  vec3 normal = normalize(vNormal_);
  float facing = clamp(dot(normal, normalize(vEye)), 0.0, 1.0);
  vec3 side = cross(normalize(vWay), normalize(vEye));
  float across = clamp(dot(normal, length(side) < 1e-3 ? vec3(1.0, 0.0, 0.0) : normalize(side)), -1.0, 1.0);
  float run = fract(vRun / vGap);
  vec3 colour = uInk;
  float show = 1.0;
#if PASS == 2
  colour = uRim;
#elif STYLE == 1
  // A drop of light: a sharp front and a long tail behind it.
  float front = 1.0 - smoothstep(0.95, 1.0, run);
  float drop_ = pow(run, 4.0) * front;
  vec3 glow = mix(vTint, uInk, 0.12);
  glow = glow / max(max(glow.r, glow.g), max(glow.b, 0.25));
  colour = mix(glow * (0.5 + 0.25 * vStrong) * (0.7 + 0.3 * facing), uHot, drop_);
  colour = mix(colour, uHot, drop_ * pow(facing, 2.0) * 0.6);
#if PASS == 3
  show = pow(facing, 2.6) * (0.08 + 0.6 * drop_) * (0.35 + 0.65 * vStrong);
  colour = mix(glow, uInk, 0.5);
#endif
#elif STYLE == 2
  // Chevrons that wrap the wire and point the way from every side.
  float at = (vRun - abs(across) * vRadius * 1.15) / vGap;
  float part_ = abs(fract(at) - 0.5) * 2.0;
  float soft = clamp(1.6 / (vGap * vPx), 0.02, 0.5);
  float band = smoothstep(0.52 - soft, 0.52 + soft, part_);
  float light = dot(vTint, vec3(0.3, 0.6, 0.1));
  vec3 low = light < 0.12 ? vec3(0.05, 0.055, 0.07) : vTint * 0.5;
  vec3 high = mix(vTint, vec3(1.0), light < 0.12 ? 0.62 : 0.66);
  colour = mix(low, high, band) * (0.72 + 0.28 * facing);
#elif STYLE == 3
  colour = mix(uInk * 0.82, uHot, smoothstep(0.35, 0.92, run) * 0.75) * (0.8 + 0.2 * facing);
#endif
#if PASS == 0
  show *= mix(0.34, 0.62, vInside);
#if STYLE == 0
  // The arrows are the mark on a wire that shows, so the line is only in its two black ends.
  show *= vHeld;
#endif
#endif
  gl_FragColor = vec4(colour, show * uShow * vShown);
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
