#version 300 es
// Shared by the chess shaders (chess.frag, chess_mesh.frag): materials, light,
// environment and the Fresnel law.
precision highp float;
precision highp int;

uniform int u_mode[2];    // per side: 0 metal, 1 glass, 2 stone
uniform vec3 u_color[2];  // conductor F0 or stone albedo
uniform float u_f0[2];
uniform float u_ior[2];
uniform vec3 u_absorb[2];
uniform vec3 u_light;     // towards the key light

vec3 env(vec3 d) {
    vec3 floorC = vec3(0.06, 0.06, 0.07);
    vec3 sky = mix(vec3(0.30, 0.32, 0.36), vec3(0.85, 0.87, 0.92), clamp(d.z, 0.0, 1.0));
    vec3 c = mix(floorC, sky, smoothstep(-0.15, 0.1, d.z));
    float key = pow(max(dot(d, u_light), 0.0), 120.0) * 6.0;
    float fill = pow(max(dot(d, normalize(vec3(-0.7, 0.4, 0.6))), 0.0), 30.0) * 0.6;
    return c + vec3(key + fill);
}

float schlick(float f0, float c) { return f0 + (1.0 - f0) * pow(1.0 - c, 5.0); }
vec3 schlick3(vec3 f0, float c) { return f0 + (1.0 - f0) * pow(1.0 - c, 5.0); }

float diffuse(vec3 n) { return 0.25 + 0.75 * max(dot(n, u_light), 0.0); }


// The board's top or its rim, unlit.
vec3 boardColor(vec3 p) {
    if (max(abs(p.x), abs(p.y)) > 4.0 || p.z < -1e-3) return vec3(0.16, 0.10, 0.07);
    ivec2 c = ivec2(floor(p.xy + 4.0));
    return ((c.x + c.y) % 2 == 0) ? vec3(0.30, 0.20, 0.14) : vec3(0.82, 0.75, 0.62);
}

// What a ray leaving the scene sees: the board's top (lit, unshadowed) where it
// meets it going down, else the environment.
vec3 seen(vec3 o, vec3 d) {
    if (d.z < 0.0 && o.z > 0.0) {
        vec3 h = o + d * (-o.z / d.z);
        if (max(abs(h.x), abs(h.y)) <= 4.3) return boardColor(h) * diffuse(vec3(0.0, 0.0, 1.0));
    }
    return env(d);
}
