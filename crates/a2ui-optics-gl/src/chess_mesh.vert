#version 300 es
// A supplied piece mesh, drawn unchanged: its own coordinates are normalised
// (centred base, scaled to the piece's height) and placed on its square here.
precision highp float;

in vec3 a_pos;
in vec3 a_nrm;
uniform vec3 u_origin;    // the mesh's base centre, its own units
uniform float u_scale;    // its units -> squares
uniform vec3 u_place;     // the square centre
uniform float u_flip;     // -1 turns a black knight half a turn about z
uniform float u_mirror;   // -1 mirrors through the board's top (the reflection)
uniform vec2 u_view;
uniform vec3 u_right;
uniform vec3 u_up;
uniform vec3 u_fwd;
uniform vec4 u_window;
out vec3 v_world;
out vec3 v_nrm;

void main() {
    vec3 q = (a_pos - u_origin) * u_scale;
    vec3 w = u_place + vec3(q.xy * u_flip, q.z * u_mirror);
    v_world = w;
    v_nrm = vec3(a_nrm.xy * u_flip, a_nrm.z * u_mirror);
    float k = min(u_view.x / (u_window.y - u_window.x), u_view.y / (u_window.w - u_window.z));
    vec2 mid = vec2(u_window.x + u_window.y, u_window.z + u_window.w) * 0.5;
    vec2 s = (vec2(dot(u_right, w), dot(u_up, w)) - mid) * k;
    gl_Position = vec4(s * 2.0 / u_view, dot(u_fwd, w) / 40.0, 1.0);
}
