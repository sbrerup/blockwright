//! Draws the 3D view: the build's blocks, the ground grid, and what the editor lays over them
//! (the block under the pointer, the selection, previews of blocks about to be placed, mirror
//! planes). What to draw comes from the editor; this file only knows how.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use blockwright_core::editor::view::View;
use blockwright_core::editor::Editor;
use blockwright_core::render::camera::{mul, to_f32, translation, Frustum, Mat4};
use blockwright_core::render::mesher::{CellMesh, MeshData};
use blockwright_core::world::{BlockBox, CHUNK};
use glow::HasContext;

use crate::glutil::Gl;
use crate::widgets::share_of;

// With smoothed edges a pixel may be shaded for a face that covers only its rim; `centroid`
// then reads the texture inside the face, and not from the neighbouring texture beyond its edge.
const BLOCK_VERTEX: &str = "
in vec3 a_position;
in vec2 a_uv;
in vec4 a_color;
uniform mat4 u_matrix;
centroid out vec2 v_uv;
out vec4 v_color;
void main() {
    v_uv = a_uv;
    v_color = a_color;
    gl_Position = u_matrix * vec4(a_position, 1.0);
}
";

const BLOCK_FRAGMENT: &str = "
centroid in vec2 v_uv;
in vec4 v_color;
uniform sampler2D u_texture;
uniform vec4 u_tint;
uniform float u_alpha_test;
out vec4 frag_color;
void main() {
    vec4 color = texture(u_texture, v_uv) * v_color * u_tint;
    if (color.a < u_alpha_test) discard;
    frag_color = color;
}
";

const FLAT_VERTEX: &str = "
in vec3 a_position;
uniform mat4 u_matrix;
void main() {
    gl_Position = u_matrix * vec4(a_position, 1.0);
}
";

const FLAT_FRAGMENT: &str = "
uniform vec4 u_color;
out vec4 frag_color;
void main() {
    frag_color = u_color;
}
";

const GRID_VERTEX: &str = "
in vec3 a_position;
uniform mat4 u_matrix;
uniform mat4 u_model;
out vec3 v_world;
void main() {
    vec4 world = u_model * vec4(a_position, 1.0);
    v_world = world.xyz;
    gl_Position = u_matrix * world;
}
";

const GRID_FRAGMENT: &str = "
in vec3 v_world;
uniform vec3 u_camera;
uniform float u_fade;
out vec4 frag_color;
float lines(vec2 p, float scale) {
    vec2 c = p / scale;
    vec2 w = fwidth(c);
    vec2 g = abs(fract(c - 0.5) - 0.5) / w;
    // Where cells shrink to a pixel or less the lines would merge into a haze, so they fade out first.
    float thin = 1.0 - clamp(max(w.x, w.y) * 2.2 - 0.1, 0.0, 1.0);
    return (1.0 - min(min(g.x, g.y), 1.0)) * thin;
}
void main() {
    vec2 p = v_world.xz;
    float d = distance(u_camera, v_world);
    float fine = lines(p, 1.0) * 0.13 * (1.0 - smoothstep(u_fade * 0.12, u_fade * 0.45, d));
    float coarse = lines(p, 16.0) * 0.26;
    float a = max(fine, coarse);
    vec3 col = vec3(0.72, 0.78, 0.9);
    vec2 ax = abs(p) / fwidth(p);
    if (ax.y < 1.2) { col = vec3(0.96, 0.38, 0.4); a = 0.85; }
    if (ax.x < 1.2) { col = vec3(0.36, 0.58, 0.98); a = 0.85; }
    a *= 1.0 - smoothstep(u_fade * 0.55, u_fade, d);
    if (a < 0.003) discard;
    frag_color = vec4(col, a);
}
";

const BACKDROP_VERTEX: &str = "
in vec3 a_position;
out vec2 v_at;
void main() {
    v_at = a_position.xy + 0.5;
    gl_Position = vec4(a_position.xy * 2.0, 0.0, 1.0);
}
";

/// The glow behind the build: lighter a little above the middle, darker towards the corners.
const BACKDROP_FRAGMENT: &str = "
in vec2 v_at;
out vec4 frag_color;
void main() {
    vec2 from_centre = vec2((v_at.x - 0.5) / 0.5, (v_at.y - 0.65) / 0.65);
    float t = clamp(length(from_centre) / 1.41421, 0.0, 1.0);
    vec3 inner = vec3(0.149, 0.176, 0.231);
    vec3 middle = vec3(0.090, 0.106, 0.137);
    vec3 outer = vec3(0.063, 0.075, 0.102);
    vec3 color = t < 0.6 ? mix(inner, middle, t / 0.6) : mix(middle, outer, (t - 0.6) / 0.4);
    frag_color = vec4(color, 1.0);
}
";

/// A mesh of blocks on the graphics card.
struct GpuMesh {
    vertex_array: glow::VertexArray,
    vertices: glow::Buffer,
    indices: glow::Buffer,
    count: i32,
}

impl GpuMesh {
    fn new(gl: &Gl, data: &MeshData) -> Result<GpuMesh, String> {
        unsafe {
            let vertex_array = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vertex_array));
            let vertices = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertices));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, data.vertex_bytes(), glow::STATIC_DRAW);
            let indices = gl.create_buffer()?;
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(indices));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, data.index_bytes(), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 24, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 24, 12);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 4, glow::UNSIGNED_BYTE, true, 24, 20);
            gl.bind_vertex_array(None);
            Ok(GpuMesh { vertex_array, vertices, indices, count: data.indices.len() as i32 })
        }
    }

    fn draw(&self, gl: &Gl) {
        unsafe {
            gl.bind_vertex_array(Some(self.vertex_array));
            gl.draw_elements(glow::TRIANGLES, self.count, glow::UNSIGNED_INT, 0);
        }
    }

    fn destroy(&self, gl: &Gl) {
        unsafe {
            gl.delete_vertex_array(self.vertex_array);
            gl.delete_buffer(self.vertices);
            gl.delete_buffer(self.indices);
        }
    }
}

/// The two meshes of a chunk or of a preview: solid blocks, and see-through ones.
#[derive(Default)]
struct GpuCell {
    opaque: Option<GpuMesh>,
    translucent: Option<GpuMesh>,
}

impl GpuCell {
    fn new(gl: &Gl, mesh: &CellMesh) -> Result<GpuCell, String> {
        let upload = |data: &Option<MeshData>| data.as_ref().filter(|d| !d.indices.is_empty()).map(|d| GpuMesh::new(gl, d)).transpose();
        Ok(GpuCell { opaque: upload(&mesh.opaque)?, translucent: upload(&mesh.translucent)? })
    }

    fn destroy(&self, gl: &Gl) {
        for mesh in [&self.opaque, &self.translucent].into_iter().flatten() {
            mesh.destroy(gl);
        }
    }
}

struct Chunk {
    /// The chunk's corner in blocks.
    origin: [f64; 3],
    cell: GpuCell,
}

/// A shape made of positions only: the edges of a cube, a cube, a square.
struct Shape {
    vertex_array: glow::VertexArray,
    buffer: glow::Buffer,
    mode: u32,
    count: i32,
}

impl Shape {
    fn new(gl: &Gl, mode: u32, positions: &[[f32; 3]]) -> Result<Shape, String> {
        let bytes: Vec<u8> = positions.iter().flatten().flat_map(|v| v.to_ne_bytes()).collect();
        unsafe {
            let vertex_array = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vertex_array));
            let buffer = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 12, 0);
            gl.bind_vertex_array(None);
            Ok(Shape { vertex_array, buffer, mode, count: positions.len() as i32 })
        }
    }

    fn draw(&self, gl: &Gl) {
        unsafe {
            gl.bind_vertex_array(Some(self.vertex_array));
            gl.draw_arrays(self.mode, 0, self.count);
        }
    }

    fn destroy(&self, gl: &Gl) {
        unsafe {
            gl.delete_vertex_array(self.vertex_array);
            gl.delete_buffer(self.buffer);
        }
    }
}

const CUBE_CORNERS: [[f32; 3]; 8] =
    [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]];
const CUBE_EDGES: [usize; 24] = [0, 1, 1, 2, 2, 3, 3, 0, 4, 5, 5, 6, 6, 7, 7, 4, 0, 4, 1, 5, 2, 6, 3, 7];
const CUBE_TRIANGLES: [usize; 36] = [0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6, 0, 5, 1, 0, 4, 5, 3, 2, 6, 3, 6, 7, 0, 3, 7, 0, 7, 4, 1, 5, 6, 1, 6, 2];
/// A square of side 1 around the origin, in the plane of x and y.
const SQUARE: [[f32; 3]; 6] = [[-0.5, -0.5, 0.0], [0.5, -0.5, 0.0], [0.5, 0.5, 0.0], [-0.5, -0.5, 0.0], [0.5, 0.5, 0.0], [-0.5, 0.5, 0.0]];

/// Moves the unit cube to `min` and stretches it to `size`.
fn box_matrix(min: [f64; 3], size: [f64; 3]) -> Mat4 {
    [size[0], 0.0, 0.0, 0.0, 0.0, size[1], 0.0, 0.0, 0.0, 0.0, size[2], 0.0, min[0], min[1], min[2], 1.0]
}

/// Puts the unit square at `centre`, spanning the vectors `across` and `along`.
fn square_matrix(centre: [f64; 3], across: [f64; 3], along: [f64; 3]) -> Mat4 {
    [across[0], across[1], across[2], 0.0, along[0], along[1], along[2], 0.0, 0.0, 0.0, 1.0, 0.0, centre[0], centre[1], centre[2], 1.0]
}

fn rgba(hex: u32, alpha: f32) -> [f32; 4] {
    [((hex >> 16) & 255) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0, alpha]
}

/// A block's own box around a cell, as the box to outline: a block of the selection grows a
/// little so its lines do not fight with the blocks' own faces.
fn region_box(region: &BlockBox, grow: f64) -> ([f64; 3], [f64; 3]) {
    let min = [region.min[0] as f64 - grow, region.min[1] as f64 - grow, region.min[2] as f64 - grow];
    let size = [
        (region.max[0] - region.min[0] + 1) as f64 + 2.0 * grow,
        (region.max[1] - region.min[1] + 1) as f64 + 2.0 * grow,
        (region.max[2] - region.min[2] + 1) as f64 + 2.0 * grow,
    ];
    (min, size)
}

struct BlockProgram {
    program: glow::Program,
    matrix: Option<glow::UniformLocation>,
    texture: Option<glow::UniformLocation>,
    tint: Option<glow::UniformLocation>,
    alpha_test: Option<glow::UniformLocation>,
}

struct FlatProgram {
    program: glow::Program,
    matrix: Option<glow::UniformLocation>,
    color: Option<glow::UniformLocation>,
}

struct GridProgram {
    program: glow::Program,
    matrix: Option<glow::UniformLocation>,
    model: Option<glow::UniformLocation>,
    camera: Option<glow::UniformLocation>,
    fade: Option<glow::UniformLocation>,
}

pub struct Renderer {
    blocks: BlockProgram,
    flat: FlatProgram,
    grid: GridProgram,
    backdrop: glow::Program,
    atlas: glow::Texture,
    /// The version of the block textures that is on the graphics card; `None` forces an upload.
    /// When chunks were last rebuilt, while more are waiting.
    chunks_updated: Option<Instant>,
    atlas_version: Option<u64>,
    chunks: HashMap<u64, Chunk>,
    ghost: GpuCell,
    ghost_version: Option<u64>,
    edges: Shape,
    cube: Shape,
    square: Shape,
    /// Triangles of blocks drawn in the last frame.
    pub triangles: usize,
}

impl Renderer {
    /// The view's OpenGL context must be current, here and for every other call.
    pub fn new(gl: &Gl) -> Result<Renderer, String> {
        let attributes = [(0, "a_position"), (1, "a_uv"), (2, "a_color")];
        let position = [(0, "a_position")];
        let blocks = gl.program(BLOCK_VERTEX, BLOCK_FRAGMENT, &attributes)?;
        let flat = gl.program(FLAT_VERTEX, FLAT_FRAGMENT, &position)?;
        let grid = gl.program(GRID_VERTEX, GRID_FRAGMENT, &position)?;
        let backdrop = gl.program(BACKDROP_VERTEX, BACKDROP_FRAGMENT, &position)?;
        unsafe {
            let atlas = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(atlas));
            // Block textures are 16 pixels wide and are meant to look like it.
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let uniform = |program, name: &str| gl.get_uniform_location(program, name);
            Ok(Renderer {
                blocks: BlockProgram {
                    program: blocks,
                    matrix: uniform(blocks, "u_matrix"),
                    texture: uniform(blocks, "u_texture"),
                    tint: uniform(blocks, "u_tint"),
                    alpha_test: uniform(blocks, "u_alpha_test"),
                },
                flat: FlatProgram { program: flat, matrix: uniform(flat, "u_matrix"), color: uniform(flat, "u_color") },
                grid: GridProgram {
                    program: grid,
                    matrix: uniform(grid, "u_matrix"),
                    model: uniform(grid, "u_model"),
                    camera: uniform(grid, "u_camera"),
                    fade: uniform(grid, "u_fade"),
                },
                backdrop,
                atlas,
                chunks_updated: None,
                atlas_version: None,
                chunks: HashMap::new(),
                ghost: GpuCell::default(),
                ghost_version: None,
                edges: Shape::new(gl, glow::LINES, &CUBE_EDGES.map(|i| CUBE_CORNERS[i]))?,
                cube: Shape::new(gl, glow::TRIANGLES, &CUBE_TRIANGLES.map(|i| CUBE_CORNERS[i]))?,
                square: Shape::new(gl, glow::TRIANGLES, &SQUARE)?,
                triangles: 0,
            })
        }
    }

    pub fn destroy(&mut self, gl: &Gl) {
        for chunk in self.chunks.values() {
            chunk.cell.destroy(gl);
        }
        self.chunks.clear();
        self.ghost.destroy(gl);
        self.ghost = GpuCell::default();
        for shape in [&self.edges, &self.cube, &self.square] {
            shape.destroy(gl);
        }
        unsafe {
            gl.delete_texture(self.atlas);
            for program in [self.blocks.program, self.flat.program, self.grid.program, self.backdrop] {
                gl.delete_program(program);
            }
        }
    }

    /// The block textures were swapped for another set: everything that depends on them is fetched again.
    pub fn assets_changed(&mut self) {
        self.atlas_version = None;
        self.ghost_version = None;
    }

    /// Rebuilds chunks that are out of date for part of the frame; the rest waits for the next one.
    fn update_chunks(&mut self, gl: &Gl, editor: &mut Editor) {
        let start = Instant::now();
        let budget = share_of(self.chunks_updated.map_or(Duration::ZERO, |last| start - last));
        while let Some(update) = editor.next_chunk_update() {
            if let Some(old) = self.chunks.remove(&update.key) {
                old.cell.destroy(gl);
            }
            if let Some(mesh) = &update.mesh {
                match GpuCell::new(gl, mesh) {
                    Ok(cell) => {
                        let origin = [(update.pos[0] * CHUNK) as f64, (update.pos[1] * CHUNK) as f64, (update.pos[2] * CHUNK) as f64];
                        self.chunks.insert(update.key, Chunk { origin, cell });
                    }
                    Err(message) => eprintln!("a part of the build could not be drawn: {message}"),
                }
            }
            if start.elapsed() > budget {
                break;
            }
        }
        self.chunks_updated = (editor.pending_chunks() > 0).then(Instant::now);
    }

    fn sync_atlas(&mut self, gl: &Gl, editor: &Editor) {
        let assets = &editor.bakery.assets;
        if self.atlas_version == Some(assets.texture_version) {
            return;
        }
        self.atlas_version = Some(assets.texture_version);
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                assets.width() as i32,
                assets.height() as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(assets.pixels())),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    fn sync_ghost(&mut self, gl: &Gl, view: &View) {
        let version = view.ghost.as_ref().map(|ghost| ghost.version);
        if version == self.ghost_version {
            return;
        }
        self.ghost_version = version;
        self.ghost.destroy(gl);
        self.ghost = match &view.ghost {
            Some(ghost) => GpuCell::new(gl, &ghost.mesh).unwrap_or_default(),
            None => GpuCell::default(),
        };
    }

    /// Draws one frame into the framebuffer that is bound, `width` × `height` pixels.
    pub fn draw(&mut self, gl: &Gl, editor: &mut Editor, width: i32, height: i32) {
        self.update_chunks(gl, editor);
        // Meshing may have added colour tiles to the textures, so they are checked after it.
        self.sync_ghost(gl, &editor.view);
        self.sync_atlas(gl, editor);

        let view = &editor.view;
        let camera = &view.camera;
        let aspect = width.max(1) as f64 / height.max(1) as f64;
        let view_projection = camera.view_projection(aspect);
        let eye = camera.position();
        let frustum = Frustum::new(&view_projection);
        let at = |m: &Mat4| to_f32(&mul(&view_projection, m));

        unsafe {
            gl.viewport(0, 0, width, height);
            gl.disable(glow::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            gl.depth_mask(true);
            gl.clear_color(0.071, 0.082, 0.106, 1.0);
            gl.clear_depth(1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);

            // The backdrop.
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.use_program(Some(self.backdrop));
            self.square.draw(gl);

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);

            // Solid blocks.
            gl.enable(glow::CULL_FACE);
            gl.cull_face(glow::BACK);
            gl.use_program(Some(self.blocks.program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
            gl.uniform_1_i32(self.blocks.texture.as_ref(), 0);
            gl.uniform_4_f32(self.blocks.tint.as_ref(), 1.0, 1.0, 1.0, 1.0);
            gl.uniform_1_f32(self.blocks.alpha_test.as_ref(), 0.5);
            let radius = (CHUNK as f64) * 3f64.sqrt() / 2.0 + 1.5;
            let half = CHUNK as f64 / 2.0;
            let mut visible: Vec<(f64, &Chunk)> = Vec::new();
            let mut triangles = 0;
            for chunk in self.chunks.values() {
                let centre = [chunk.origin[0] + half, chunk.origin[1] + half, chunk.origin[2] + half];
                if !frustum.intersects_sphere(centre, radius) {
                    continue;
                }
                let distance = (centre[0] - eye[0]).powi(2) + (centre[1] - eye[1]).powi(2) + (centre[2] - eye[2]).powi(2);
                visible.push((distance, chunk));
                if let Some(mesh) = &chunk.cell.opaque {
                    gl.uniform_matrix_4_f32_slice(self.blocks.matrix.as_ref(), false, &at(&translation(chunk.origin)));
                    mesh.draw(gl);
                    triangles += mesh.count as usize / 3;
                }
            }

            // The selection's edges, where no block hides them.
            gl.use_program(Some(self.flat.program));
            gl.disable(glow::CULL_FACE);
            let selection = view.selection.as_ref().map(|region| {
                let (min, size) = region_box(region, 0.01);
                at(&box_matrix(min, size))
            });
            if let Some(matrix) = &selection {
                self.flat_color(gl, matrix, rgba(0x7ee0a8, 1.0));
                self.edges.draw(gl);
            }

            // From here on everything is laid over what is there, and nothing hides what comes later.
            gl.enable(glow::BLEND);
            gl.depth_mask(false);

            if view.grid_visible {
                let fade = (camera.distance * 5.0).max(260.0);
                let centre = [camera.target[0].round(), view.grid_y as f64 - 0.012, camera.target[2].round()];
                let side = fade * 2.4;
                let model = square_matrix(centre, [side, 0.0, 0.0], [0.0, 0.0, side]);
                gl.use_program(Some(self.grid.program));
                gl.uniform_matrix_4_f32_slice(self.grid.matrix.as_ref(), false, &to_f32(&view_projection));
                gl.uniform_matrix_4_f32_slice(self.grid.model.as_ref(), false, &to_f32(&model));
                gl.uniform_3_f32(self.grid.camera.as_ref(), eye[0] as f32, eye[1] as f32, eye[2] as f32);
                gl.uniform_1_f32(self.grid.fade.as_ref(), fade as f32);
                self.square.draw(gl);
                gl.use_program(Some(self.flat.program));
            }

            // Mirror planes.
            let mirror = &view.mirror;
            if mirror.x.is_some() || mirror.z.is_some() {
                let around = mirror.around.as_ref();
                let size = match around {
                    Some(b) => (0..3).map(|a| (b.max[a] - b.min[a] + 9) as f64).fold(16.0, f64::max),
                    None => 32.0,
                };
                let middle = |b: &BlockBox, a: usize| (b.min[a] + b.max[a] + 1) as f64 / 2.0;
                let cy = around.map_or(view.grid_y as f64 + size / 4.0, |b| middle(b, 1));
                if let Some(x) = mirror.x {
                    let centre = [x, cy, around.map_or(0.0, |b| middle(b, 2))];
                    self.flat_color(gl, &at(&square_matrix(centre, [0.0, 0.0, size], [0.0, size, 0.0])), rgba(0xff6b6b, 0.08));
                    self.square.draw(gl);
                }
                if let Some(z) = mirror.z {
                    let centre = [around.map_or(0.0, |b| middle(b, 0)), cy, z];
                    self.flat_color(gl, &at(&square_matrix(centre, [size, 0.0, 0.0], [0.0, size, 0.0])), rgba(0x5b8cff, 0.08));
                    self.square.draw(gl);
                }
            }

            // Blocks that are not in the build yet.
            gl.use_program(Some(self.blocks.program));
            gl.enable(glow::CULL_FACE);
            if let Some(ghost) = &view.ghost {
                let origin = [ghost.pos[0] as f64, ghost.pos[1] as f64, ghost.pos[2] as f64];
                gl.uniform_matrix_4_f32_slice(self.blocks.matrix.as_ref(), false, &at(&translation(origin)));
                if let Some(mesh) = &self.ghost.opaque {
                    let tint = rgba(0xd8ecff, 0.72);
                    gl.uniform_4_f32(self.blocks.tint.as_ref(), tint[0], tint[1], tint[2], tint[3]);
                    gl.uniform_1_f32(self.blocks.alpha_test.as_ref(), 0.5);
                    // The depth first and then the colour of what is in front, so that the
                    // ghost lets the build show through, but not its own other side.
                    gl.depth_func(glow::LEQUAL);
                    gl.depth_mask(true);
                    gl.color_mask(false, false, false, false);
                    mesh.draw(gl);
                    gl.color_mask(true, true, true, true);
                    gl.depth_mask(false);
                    mesh.draw(gl);
                }
                if let Some(mesh) = &self.ghost.translucent {
                    gl.uniform_4_f32(self.blocks.tint.as_ref(), 1.0, 1.0, 1.0, 0.6);
                    gl.uniform_1_f32(self.blocks.alpha_test.as_ref(), 0.02);
                    mesh.draw(gl);
                }
            }

            // See-through blocks, the farthest first.
            gl.uniform_4_f32(self.blocks.tint.as_ref(), 1.0, 1.0, 1.0, 1.0);
            gl.uniform_1_f32(self.blocks.alpha_test.as_ref(), 0.02);
            visible.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (_, chunk) in &visible {
                if let Some(mesh) = &chunk.cell.translucent {
                    gl.uniform_matrix_4_f32_slice(self.blocks.matrix.as_ref(), false, &at(&translation(chunk.origin)));
                    mesh.draw(gl);
                    triangles += mesh.count as usize / 3;
                }
            }
            self.triangles = triangles;
            gl.bind_texture(glow::TEXTURE_2D, None);

            // The selection: its edges through everything, faintly, and a tinge over its space.
            gl.use_program(Some(self.flat.program));
            gl.disable(glow::CULL_FACE);
            if let Some(matrix) = &selection {
                gl.disable(glow::DEPTH_TEST);
                self.flat_color(gl, matrix, rgba(0x7ee0a8, 0.28));
                self.edges.draw(gl);
                gl.enable(glow::DEPTH_TEST);
                self.flat_color(gl, matrix, rgba(0x5fd89a, 0.09));
                self.cube.draw(gl);
            }

            // The block under the pointer, and the side of it that would be built on.
            if let Some(hover) = &view.hover {
                let b = hover.bbox.map(|v| v as f64);
                let cell = hover.cell.map(|v| v as f64);
                let e = 0.004;
                let min = [cell[0] + b[0] - e, cell[1] + b[1] - e, cell[2] + b[2] - e];
                let size = [b[3] - b[0] + 2.0 * e, b[4] - b[1] + 2.0 * e, b[5] - b[2] + 2.0 * e];
                self.flat_color(gl, &at(&box_matrix(min, size)), [1.0, 1.0, 1.0, 0.9]);
                self.edges.draw(gl);
                if let Some(face) = hover.face {
                    let axis = face / 2;
                    // Faces are numbered down, up, north, south, west, east: odd ones point the positive way.
                    let sign = if face % 2 == 1 { 1.0 } else { -1.0 };
                    let half = [(b[3] - b[0]) / 2.0, (b[4] - b[1]) / 2.0, (b[5] - b[2]) / 2.0];
                    let mut centre = [cell[0] + (b[0] + b[3]) / 2.0, cell[1] + (b[1] + b[4]) / 2.0, cell[2] + (b[2] + b[5]) / 2.0];
                    // The axes are y, z, x for the faces' numbering; the two others span the square.
                    let normal = [1, 2, 0][axis];
                    centre[normal] += sign * (half[normal] + 0.006);
                    let (u, v) = ((normal + 1) % 3, (normal + 2) % 3);
                    let mut across = [0.0; 3];
                    let mut along = [0.0; 3];
                    across[u] = half[u] * 2.0;
                    along[v] = half[v] * 2.0;
                    self.flat_color(gl, &at(&square_matrix(centre, across, along)), [1.0, 1.0, 1.0, 0.28]);
                    self.square.draw(gl);
                }
            }

            // The outline of a shape or a selection that is being dragged out.
            if let Some(region) = &view.preview_box {
                let (min, size) = region_box(region, 0.0);
                gl.disable(glow::DEPTH_TEST);
                self.flat_color(gl, &at(&box_matrix(min, size)), rgba(0xffd166, 0.95));
                self.edges.draw(gl);
                gl.enable(glow::DEPTH_TEST);
            }

            gl.depth_mask(true);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }

    unsafe fn flat_color(&self, gl: &Gl, matrix: &[f32; 16], color: [f32; 4]) {
        gl.uniform_matrix_4_f32_slice(self.flat.matrix.as_ref(), false, matrix);
        gl.uniform_4_f32(self.flat.color.as_ref(), color[0], color[1], color[2], color[3]);
    }
}
