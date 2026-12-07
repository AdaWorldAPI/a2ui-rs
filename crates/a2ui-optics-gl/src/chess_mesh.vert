#version 300 es
// A supplied piece mesh, drawn unchanged: its own coordinates are normalised
// (centred base, scaled to the piece's height) and placed on its square here.
// A Y-up mesh (glTF) is turned to the scene's Z-up axes first.
precision highp float;

in vec3 a_pos;
in vec3 a_nrm;
in vec2 a_uv;
uniform int u_yup;       // 1: the mesh is Y-up, (x, y, z) -> (x, -z, y)
uniform vec3 u_origin;    // the mesh's base centre, its own units
uniform float u_scale;    // its units -> squares
uniform vec3 u_place;     // the square centre
uniform float u_flip;     // -1 turns a black knight half a turn about z
uniform float u_mirror;   // -1 mirrors through the board's top (the reflection)
uniform vec2 u_stand;     // (fit, base): fit > 0 stands the piece up toward the
                          // camera, its height along +y, base at base below the centre
uniform vec2 u_view;
uniform vec3 u_right;
uniform vec3 u_up;
uniform vec3 u_fwd;
uniform vec4 u_window;
out vec3 v_world;
out vec3 v_nrm;
out vec2 v_uv;

vec3 zup(vec3 v) { return u_yup == 1 ? vec3(v.x, -v.z, v.y) : v; }

void main() {
    vec3 q = (zup(a_pos) - u_origin) * u_scale;
    vec3 n = zup(a_nrm);
    vec3 w;
    if (u_stand.x > 0.0) {
        // the piece in profile: turned a quarter about x so its front (-y)
        // faces the camera above the board and its height runs up the square
        vec3 d = vec3(q.x * u_flip, q.z, -q.y * u_flip) * u_stand.x;
        w = u_place + vec3(d.x, d.y - u_stand.y, 0.6 + d.z);
        v_nrm = vec3(n.x * u_flip, n.z, -n.y * u_flip);
    } else {
        w = u_place + vec3(q.xy * u_flip, q.z * u_mirror);
        v_nrm = vec3(n.xy * u_flip, n.z * u_mirror);
    }
    v_world = w;
    v_uv = a_uv;
    float k = min(u_view.x / (u_window.y - u_window.x), u_view.y / (u_window.w - u_window.z));
    vec2 mid = vec2(u_window.x + u_window.y, u_window.z + u_window.w) * 0.5;
    vec2 s = (vec2(dot(u_right, w), dot(u_up, w)) - mid) * k;
    gl_Position = vec4(s * 2.0 / u_view, dot(u_fwd, w) / 40.0, 1.0);
}
