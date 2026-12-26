//! Three-vectors and turns. Sine and cosine come from `libm`, so every target gets the same bits.

pub type V3 = [f64; 3];
/// Rows of a turn: `m[row][column]`.
pub type M3 = [[f64; 3]; 3];

pub const IDENTITY: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
/// `m` applied to `v`.
pub fn turn(m: &M3, v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}
pub fn compose(a: &M3, b: &M3) -> M3 {
    let column = |c: usize| turn(a, [b[0][c], b[1][c], b[2][c]]);
    let [x, y, z] = [column(0), column(1), column(2)];
    [0, 1, 2].map(|r| [x[r], y[r], z[r]])
}
pub fn transpose(m: &M3) -> M3 {
    [0, 1, 2].map(|r| [m[0][r], m[1][r], m[2][r]])
}
/// The Z axis of a frame turned by `m`.
pub fn z_axis(m: &M3) -> V3 {
    [m[0][2], m[1][2], m[2][2]]
}

/// A right-handed turn of `angle` radians about the unit vector `axis`.
pub fn about(axis: V3, angle: f64) -> M3 {
    let (s, c) = libm::sincos(angle);
    let [x, y, z] = axis;
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

/// `m` with its columns made unit and square again, which a long run of small turns wears off.
pub fn squared(m: &M3) -> M3 {
    let columns = transpose(m);
    let x = scale(columns[0], 1.0 / norm(columns[0]));
    let y = sub(columns[1], scale(x, dot(x, columns[1])));
    let y = scale(y, 1.0 / norm(y));
    transpose(&[x, y, cross(x, y)])
}

/// A turn as `[x, y, z, w]`, for a page.
pub fn quaternion(m: &M3) -> [f64; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let (i, w) = [m[0][0], m[1][1], m[2][2], trace]
        .into_iter()
        .enumerate()
        .fold(
            (0, f64::MIN),
            |best, (i, v)| if v > best.1 { (i, v) } else { best },
        );
    let mut q = [0.0; 4];
    if i == 3 {
        q = [
            m[2][1] - m[1][2],
            m[0][2] - m[2][0],
            m[1][0] - m[0][1],
            1.0 + w,
        ];
    } else {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        q[i] = 1.0 + m[i][i] - m[j][j] - m[k][k];
        q[j] = m[j][i] + m[i][j];
        q[k] = m[k][i] + m[i][k];
        q[3] = m[k][j] - m[j][k];
    }
    let length = (q.iter().map(|v| v * v).sum::<f64>()).sqrt();
    q.map(|v| v / length)
}
