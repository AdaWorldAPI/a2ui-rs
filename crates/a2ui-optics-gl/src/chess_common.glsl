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

