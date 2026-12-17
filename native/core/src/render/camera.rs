//! The view's camera: an orbit around a target point, and the small amount of matrix
//! arithmetic that drawing and picking need.

use crate::world::BlockBox;

/// A 4×4 matrix in column-major order, as OpenGL reads it.
pub type Mat4 = [f64; 16];
pub type Vec3 = [f64; 3];

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: Vec3, s: f64) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn length(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}

pub fn normalize(a: Vec3) -> Vec3 {
    let l = length(a);
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        a
    }
}

pub const IDENTITY: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `a * b`: the transform that applies `b` first.
pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut v = 0.0;
            for k in 0..4 {
                v += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = v;
        }
    }
    out
}

/// A point through the matrix, as clip coordinates (x, y, z, w).
pub fn transform(m: &Mat4, p: Vec3) -> [f64; 4] {
    let mut out = [0.0; 4];
    for (row, o) in out.iter_mut().enumerate() {
        *o = m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row];
    }
    out
}

pub fn translation(t: Vec3) -> Mat4 {
    let mut m = IDENTITY;
    m[12] = t[0];
    m[13] = t[1];
    m[14] = t[2];
    m
}

pub fn to_f32(m: &Mat4) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for (o, v) in out.iter_mut().zip(m) {
        *o = *v as f32;
    }
    out
}

pub fn perspective(fov_degrees: f64, aspect: f64, near: f64, far: f64) -> Mat4 {
    let f = 1.0 / (fov_degrees * std::f64::consts::PI / 360.0).tan();
    let mut m = [0.0; 16];
    m[0] = f / aspect;
    m[5] = f;
    m[10] = (far + near) / (near - far);
    m[11] = -1.0;
    m[14] = 2.0 * far * near / (near - far);
    m
}

pub fn orthographic(left: f64, right: f64, bottom: f64, top: f64, near: f64, far: f64) -> Mat4 {
    let mut m = IDENTITY;
    m[0] = 2.0 / (right - left);
    m[5] = 2.0 / (top - bottom);
    m[10] = -2.0 / (far - near);
    m[12] = -(right + left) / (right - left);
    m[13] = -(top + bottom) / (top - bottom);
    m[14] = -(far + near) / (far - near);
    m
}

/// The axes of a camera at `eye` looking at `target`: right, up and backwards.
fn camera_axes(eye: Vec3, target: Vec3) -> (Vec3, Vec3, Vec3) {
    let mut z = normalize(sub(eye, target));
    if length(z) == 0.0 {
        z = [0.0, 0.0, 1.0];
    }
    let mut x = cross([0.0, 1.0, 0.0], z);
    if length(x) < 1e-12 {
        // Looking straight up or down.
        x = [1.0, 0.0, 0.0];
    }
    let x = normalize(x);
    let y = cross(z, x);
    (x, y, z)
}

/// The matrix that moves the world in front of a camera at `eye` looking at `target`.
pub fn look_at(eye: Vec3, target: Vec3) -> Mat4 {
    let (x, y, z) = camera_axes(eye, target);
    [x[0], y[0], z[0], 0.0, x[1], y[1], z[1], 0.0, x[2], y[2], z[2], 0.0, -dot(x, eye), -dot(y, eye), -dot(z, eye), 1.0]
}

pub const FOV: f64 = 50.0;
const MAX_PITCH: f64 = 1.55;

/// Orbit camera: a target point, two angles and a distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: Vec3,
    pub yaw: f64,
    pub pitch: f64,
    pub distance: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { target: [0.0, 0.0, 0.0], yaw: std::f64::consts::PI * 0.25, pitch: 0.55, distance: 48.0 }
    }
}

impl Camera {
    pub fn position(&self) -> Vec3 {
        let cp = self.pitch.cos();
        [
            self.target[0] + self.distance * cp * self.yaw.sin(),
            self.target[1] + self.distance * self.pitch.sin(),
            self.target[2] + self.distance * cp * self.yaw.cos(),
        ]
    }

    pub fn near(&self) -> f64 {
        (self.distance / 2000.0).max(0.05)
    }

    pub fn far(&self) -> f64 {
        (self.distance * 8.0).max(2000.0)
    }

    pub fn view(&self) -> Mat4 {
        look_at(self.position(), self.target)
    }

    pub fn projection(&self, aspect: f64) -> Mat4 {
        perspective(FOV, aspect, self.near(), self.far())
    }

    pub fn view_projection(&self, aspect: f64) -> Mat4 {
        mul(&self.projection(aspect), &self.view())
    }

    /// The ray through a point of a view that is `width` × `height` large, as origin and direction.
    pub fn ray(&self, x: f64, y: f64, width: f64, height: f64) -> (Vec3, Vec3) {
        let width = width.max(1.0);
        let height = height.max(1.0);
        let ndc_x = x / width * 2.0 - 1.0;
        let ndc_y = -(y / height) * 2.0 + 1.0;
        let eye = self.position();
        let (right, up, back) = camera_axes(eye, self.target);
        let t = (FOV * std::f64::consts::PI / 360.0).tan();
        let dir = add(add(scale(right, ndc_x * t * (width / height)), scale(up, ndc_y * t)), scale(back, -1.0));
        (eye, normalize(dir))
    }

    pub fn orbit(&mut self, d_yaw: f64, d_pitch: f64) {
        self.yaw += d_yaw;
        self.pitch = (self.pitch + d_pitch).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Moves the target in the view plane by a pixel distance, in a view `height` pixels high.
    pub fn pan(&mut self, dx_pixels: f64, dy_pixels: f64, height: f64) {
        let s = (2.0 * self.distance * (FOV * std::f64::consts::PI / 360.0).tan()) / height.max(1.0);
        let (right, up, _) = camera_axes(self.position(), self.target);
        self.target = add(add(self.target, scale(right, -dx_pixels * s)), scale(up, dy_pixels * s));
    }

    /// Moves the target along the ground relative to the view direction (for keyboard movement).
    pub fn walk(&mut self, forward: f64, right: f64, up: f64) {
        let speed = (self.distance * 0.02).max(0.2);
        let (sin, cos) = self.yaw.sin_cos();
        self.target[0] += (-sin * forward + cos * right) * speed;
        self.target[2] += (-cos * forward - sin * right) * speed;
        self.target[1] += up * speed;
    }

    pub fn zoom(&mut self, factor: f64, toward: Option<Vec3>) {
        let next = (self.distance * factor).clamp(1.5, 6000.0);
        let f = next / self.distance;
        if let Some(p) = toward {
            let k = 1.0 - f;
            self.target = add(self.target, scale(sub(p, self.target), k));
        }
        self.distance = next;
    }

    pub fn set_view(&mut self, yaw: f64, pitch: f64) {
        self.yaw = yaw;
        self.pitch = pitch.clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Frames a box of blocks; without one, the middle of the grid.
    pub fn focus(&mut self, region: Option<BlockBox>, grid_y: i32) {
        match region {
            None => {
                self.target = [0.0, grid_y as f64, 0.0];
                self.distance = 48.0;
            }
            Some(b) => {
                let (center, radius) = box_sphere(&b);
                self.target = center;
                self.distance = ((radius / (FOV * std::f64::consts::PI / 360.0).sin()) * 1.05).max(6.0);
            }
        }
    }
}

/// The middle of a box of blocks and the radius of the sphere around it.
fn box_sphere(b: &BlockBox) -> (Vec3, f64) {
    let sx = (b.max[0] - b.min[0] + 1) as f64;
    let sy = (b.max[1] - b.min[1] + 1) as f64;
    let sz = (b.max[2] - b.min[2] + 1) as f64;
    ([b.min[0] as f64 + sx / 2.0, b.min[1] as f64 + sy / 2.0, b.min[2] as f64 + sz / 2.0], (sx * sx + sy * sy + sz * sz).sqrt() / 2.0)
}

/// The camera for a picture of a build alone, framed from the given angles (in degrees, as Axiom stores them).
/// Returns the combined view and projection matrix and the camera's position.
pub fn capture_camera(region: Option<BlockBox>, yaw_degrees: f64, pitch_degrees: f64) -> (Mat4, Vec3) {
    let fov = 30.0;
    let b = region.unwrap_or(BlockBox { min: [0, 0, 0], max: [0, 0, 0] });
    let (center, radius) = box_sphere(&b);
    let dist = (radius / (fov * std::f64::consts::PI / 360.0).sin()) * 1.02;
    let yaw = yaw_degrees * std::f64::consts::PI / 180.0;
    let pitch = pitch_degrees * std::f64::consts::PI / 180.0;
    let eye = [center[0] + dist * pitch.cos() * yaw.sin(), center[1] + dist * pitch.sin(), center[2] + dist * pitch.cos() * yaw.cos()];
    let near = (dist - radius * 1.5).max(0.1);
    let far = dist + radius * 1.5;
    (mul(&perspective(fov, 1.0, near, far), &look_at(eye, center)), eye)
}

/// The camera of the palette's block pictures: one block seen from above its north-west corner, without perspective.
pub fn icon_camera() -> Mat4 {
    let r = 0.84;
    let eye = [0.5 - 2.0, 0.5 + 1.64, 0.5 - 2.0];
    mul(&orthographic(-r, r, -r, r, 0.1, 10.0), &look_at(eye, [0.5, 0.5, 0.5]))
}

/// The six planes that bound what a camera sees, for skipping what lies outside.
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [[f64; 4]; 6],
}

impl Frustum {
    pub fn new(view_projection: &Mat4) -> Frustum {
        let m = view_projection;
        let row = |r: usize| [m[r], m[4 + r], m[8 + r], m[12 + r]];
        let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
        let combine = |a: [f64; 4], b: [f64; 4], sign: f64| {
            let p = [a[0] + sign * b[0], a[1] + sign * b[1], a[2] + sign * b[2], a[3] + sign * b[3]];
            let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-12);
            [p[0] / l, p[1] / l, p[2] / l, p[3] / l]
        };
        Frustum {
            planes: [combine(r3, r0, 1.0), combine(r3, r0, -1.0), combine(r3, r1, 1.0), combine(r3, r1, -1.0), combine(r3, r2, 1.0), combine(r3, r2, -1.0)],
        }
    }

    pub fn intersects_sphere(&self, center: Vec3, radius: f64) -> bool {
        self.planes.iter().all(|p| p[0] * center[0] + p[1] * center[1] + p[2] * center[2] + p[3] >= -radius)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ray_through_the_middle_points_at_the_target() {
        let cam = Camera { target: [3.0, 4.0, 5.0], ..Camera::default() };
        let (origin, dir) = cam.ray(400.0, 300.0, 800.0, 600.0);
        let to_target = normalize(sub(cam.target, origin));
        assert!(length(sub(dir, to_target)) < 1e-9);
        assert!((length(sub(origin, cam.target)) - cam.distance).abs() < 1e-9);
    }

    #[test]
    fn a_point_on_a_ray_projects_back_to_where_the_ray_started() {
        let cam = Camera::default();
        let (w, h) = (800.0, 600.0);
        let (origin, dir) = cam.ray(123.0, 456.0, w, h);
        let p = add(origin, scale(dir, 30.0));
        let clip = transform(&cam.view_projection(w / h), p);
        let x = (clip[0] / clip[3] * 0.5 + 0.5) * w;
        let y = (1.0 - (clip[1] / clip[3] * 0.5 + 0.5)) * h;
        assert!((x - 123.0).abs() < 1e-6 && (y - 456.0).abs() < 1e-6, "{x} {y}");
    }

    #[test]
    fn the_frustum_keeps_what_is_in_view() {
        let cam = Camera::default();
        let f = Frustum::new(&cam.view_projection(1.5));
        assert!(f.intersects_sphere(cam.target, 1.0));
        let behind = add(cam.position(), scale(sub(cam.position(), cam.target), 2.0));
        assert!(!f.intersects_sphere(behind, 1.0));
    }
}
