// A supplied piece mesh, shaded (preceded by chess_common.glsl). Rasterised, so
// glass is approximated: Fresnel reflection of the environment over what the
// refracted ray meets (the board's top, else the environment), attenuated by
// a fixed path; no traced interior.
in vec3 v_world;
in vec3 v_nrm;
in vec2 v_uv;
uniform vec3 u_fwd;
uniform int u_side;
// "Model (as authored)": the glTF metallic-roughness material. Per colour:
// u_has = (base, normal, metal-rough, occlusion) maps set; u_pbr = (metallic,
// roughness, normal scale, occlusion strength). Base colour is sRGB, decoded on
// sampling; the other maps are linear.
uniform int u_model;
uniform vec4 u_base[2];
uniform ivec4 u_has[2];
uniform vec4 u_pbr[2];
uniform sampler2D u_tex0;
uniform sampler2D u_tex1;
uniform sampler2D u_nor0;
uniform sampler2D u_nor1;
uniform sampler2D u_mr0;
uniform sampler2D u_mr1;
uniform sampler2D u_ao0;
uniform sampler2D u_ao1;
out vec4 outColor;

// The normal map in a cotangent frame built from screen-space derivatives
// (Schüler), so the mesh needs no TANGENT attribute; the frame follows the
// drawn geometry, mirrored reflection pass included. glTF's +Y points up the
// image while the frame's bitangent follows +v (down the image): green flips.
vec3 perturb(vec3 n, vec3 tn) {
    vec3 dp1 = dFdx(v_world), dp2 = dFdy(v_world);
    vec2 du1 = dFdx(v_uv), du2 = dFdy(v_uv);
    vec3 p2 = cross(dp2, n), p1 = cross(n, dp1);
    vec3 t = p2 * du1.x + p1 * du2.x;
    vec3 b = p2 * du1.y + p1 * du2.y;
    float m = max(dot(t, t), dot(b, b));
    if (!(m > 1e-20)) return n; // no usable uv gradient
    float k = inversesqrt(m);
    return normalize(mat3(t * k, -b * k, n) * tn);
}

void main() {
    vec3 n = normalize(gl_FrontFacing ? v_nrm : -v_nrm);
    vec3 rd = u_fwd;
    if (dot(n, rd) > 0.0) n = -n;
    vec3 col;
    if (u_model == 1) {
        bool w = u_side == 0;
        ivec4 has = u_has[u_side];
        vec4 pbr = u_pbr[u_side];
        vec3 alb = u_base[u_side].rgb;
        if (has.x == 1) alb *= (w ? texture(u_tex0, v_uv) : texture(u_tex1, v_uv)).rgb;
        if (has.y == 1) {
            vec3 tn = (w ? texture(u_nor0, v_uv) : texture(u_nor1, v_uv)).xyz * 2.0 - 1.0;
            tn.xy *= pbr.z;
            n = perturb(n, normalize(tn));
        }
        float metal = pbr.x, rough = pbr.y;
        if (has.z == 1) {
            vec4 mr = w ? texture(u_mr0, v_uv) : texture(u_mr1, v_uv);
            rough *= mr.g;
            metal *= mr.b;
        }
        float ao = 1.0;
        if (has.w == 1) ao = mix(1.0, (w ? texture(u_ao0, v_uv) : texture(u_ao1, v_uv)).r, pbr.w);
        rough = clamp(rough, 0.04, 1.0);
        float c = clamp(dot(-rd, n), 0.0, 1.0);
        vec3 r = reflect(rd, n);
        vec3 f0 = mix(vec3(0.04), alb, metal);
        // Schlick with the grazing rise damped by roughness; no prefiltered
        // environment, so a rough surface sees the diffuse light instead of a
        // sharp reflection, and its highlight widens.
        vec3 F = f0 + (max(vec3(1.0 - rough), f0) - f0) * pow(1.0 - c, 5.0);
        float gloss = (1.0 - rough) * (1.0 - rough);
        vec3 spec_env = mix(vec3(diffuse(n)), env(r), gloss);
        float e = mix(256.0, 8.0, rough);
        vec3 hl = vec3(pow(max(dot(r, u_light), 0.0), e) * mix(2.0, 0.3, rough));
        col = (alb * (1.0 - metal) * diffuse(n) * (vec3(1.0) - F) + spec_env * F) * ao + hl * F;
    } else {
        float c = clamp(dot(-rd, n), 0.0, 1.0);
        vec3 r = reflect(rd, n);
        vec3 hl = vec3(pow(max(dot(r, u_light), 0.0), 80.0) * 2.0);
        if (u_mode[u_side] == 0) {
            col = schlick3(u_color[u_side], c) * (env(r) + hl);
        } else if (u_mode[u_side] == 2) {
            float F = schlick(u_f0[u_side], c);
            col = mix(u_color[u_side] * diffuse(n), env(r), F) + hl * F;
        } else {
            float F = schlick(u_f0[u_side], c);
            vec3 t = refract(rd, n, 1.0 / u_ior[u_side]);
            col = mix(seen(v_world, t) * exp(-u_absorb[u_side] * 0.5), env(r), F) + hl * F;
        }
    }
    outColor = vec4(col, 1.0);
}
