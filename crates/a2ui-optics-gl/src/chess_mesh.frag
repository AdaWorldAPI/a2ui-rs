// A supplied piece mesh, shaded (preceded by chess_common.glsl). Rasterised, so
// glass is approximated: Fresnel reflection of the environment over what the
// refracted ray meets (the board's top, else the environment), attenuated by
// a fixed path; no traced interior.
in vec3 v_world;
in vec3 v_nrm;
in vec2 v_uv;
uniform vec3 u_fwd;
uniform int u_side;
// "Model (as authored)": base colour = factor * texture (sRGB, decoded on sampling)
uniform int u_model;
uniform vec4 u_base[2];
uniform int u_has_tex[2];
uniform sampler2D u_tex0;
uniform sampler2D u_tex1;
out vec4 outColor;

void main() {
    vec3 n = normalize(gl_FrontFacing ? v_nrm : -v_nrm);
    vec3 rd = u_fwd;
    if (dot(n, rd) > 0.0) n = -n;
    float c = clamp(dot(-rd, n), 0.0, 1.0);
    vec3 r = reflect(rd, n);
    vec3 hl = vec3(pow(max(dot(r, u_light), 0.0), 80.0) * 2.0);
    vec3 col;
    if (u_model == 1) {
        vec4 t = u_side == 0 ? texture(u_tex0, v_uv) : texture(u_tex1, v_uv);
        vec3 alb = u_base[u_side].rgb * (u_has_tex[u_side] == 1 ? t.rgb : vec3(1.0));
        float F = schlick(u_f0[u_side], c);
        col = mix(alb * diffuse(n), env(r), F) + hl * F;
    } else if (u_mode[u_side] == 0) {
        col = schlick3(u_color[u_side], c) * (env(r) + hl);
    } else if (u_mode[u_side] == 2) {
        float F = schlick(u_f0[u_side], c);
        col = mix(u_color[u_side] * diffuse(n), env(r), F) + hl * F;
    } else {
        float F = schlick(u_f0[u_side], c);
        vec3 t = refract(rd, n, 1.0 / u_ior[u_side]);
        col = mix(seen(v_world, t) * exp(-u_absorb[u_side] * 0.5), env(r), F) + hl * F;
    }
    outColor = vec4(col, 1.0);
}
