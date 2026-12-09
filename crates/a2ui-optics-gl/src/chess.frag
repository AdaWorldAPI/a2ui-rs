// The chess scene, ray-marched (board, and the pieces that have no supplied mesh).
// Preceded by chess_common.glsl. World units are squares; the board's top is z = 0;
// square s sits at (s%8 - 3.5, s/8 - 3.5, 0). One of two fixed orthographic views.

uniform vec2 u_view;      // canvas size, px
uniform vec3 u_right;     // screen right
uniform vec3 u_up;        // screen up
uniform vec3 u_fwd;       // viewing direction
uniform vec4 u_window;    // x_min, x_max, y_min, y_max (screen plane)
uniform int u_board[64];  // 0 empty, kind 1..6 (+8 black)
uniform vec2 u_prof[96];  // 6 lathe profiles x 16 points (radius, z)
uniform int u_prof_n[6];
uniform vec4 u_blob_a[7]; // knight head: xyz = a (capsule) or centre (ellipsoid), w = type
uniform vec4 u_blob_b[7]; // xyz = b or semi-axes, w = capsule radius
uniform float u_blend;
uniform int u_blobs;      // knight blobs in use (7)
uniform int u_steps;
uniform int u_inner;      // march steps inside a glass piece (64)
uniform int u_six;        // 6: the normal's probes
// Every loop below runs to a uniform, never to a constant: a constant bound lets
// the shader compiler unroll it, and with the trace inlined into the normal, the
// reflection and the refraction that multiplies into a first-draw compile of
// seconds (measured: 9.8 s on an 8 x 8 canvas, then 2 ms per frame), which is
// the freeze a weak GPU showed.
uniform int u_meshed[12]; // 1 = this kind and colour is drawn from its supplied mesh, not here: [colour * 6 + kind - 1]
uniform int u_pass;       // 0 everything; 1 the board's reflection term only; 2 all but it
uniform int u_reflect;    // 0: the board mirrors nothing (cheapest)
uniform int u_traced;     // 1 if any piece on the board is drawn here (no supplied mesh)

out vec4 outColor;

const float BOARD = 4.3;
const float TOP = 1.6;

float profileDist(int kind, vec2 q) {
    int base = (kind - 1) * 16;
    int n = u_prof_n[kind - 1];
    float best = 1e9;
    bool inside = false;
    for (int i = 0; i < n; i++) {
        vec2 a = u_prof[base + i];
        vec2 b = u_prof[base + (i + 1 == n ? 0 : i + 1)];
        if (a.x == 0.0 && b.x == 0.0) continue; // the axis closes the profile, it is no face
        vec2 e = b - a;
        vec2 w = q - a;
        float ee = dot(e, e);
        float t = ee > 0.0 ? clamp(dot(w, e) / ee, 0.0, 1.0) : 0.0;
        best = min(best, length(w - e * t));
        if ((a.y > q.y) != (b.y > q.y)) {
            float r = a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if (r > q.x) inside = !inside;
        }
    }
    return inside ? -best : best;
}

float smin(float a, float b, float k) {
    if (k <= 0.0) return min(a, b);
    float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return b + (a - b) * h - k * h * (1.0 - h);
}

float blob(int i, vec3 p) {
    vec4 a = u_blob_a[i];
    vec4 b = u_blob_b[i];
    if (a.w < 0.5) {
        vec3 pa = p - a.xyz, ba = b.xyz - a.xyz;
        float t = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
        return length(pa - ba * t) - b.w;
    }
    vec3 q = p - a.xyz;
    float k0 = length(q / b.xyz);
    float k1 = length(q / (b.xyz * b.xyz));
    return k1 == 0.0 ? -min(b.x, min(b.y, b.z)) : k0 * (k0 - 1.0) / k1;
}

// A piece of `kind` at its square's local frame (white knight faces +x).
float pieceDist(int kind, vec3 q) {
    float d = profileDist(kind, vec2(length(q.xy), q.z));
    if (kind == 2) {
        for (int i = 0; i < u_blobs; i++) d = smin(d, blob(i, q), u_blend);
    }
    return d;
}

vec3 local(vec3 p, int sq, int code) {
    vec3 q = p - vec3(float(sq % 8) - 3.5, float(sq / 8) - 3.5, 0.0);
    if ((code & 7) == 2 && code >= 8) q.xy = -q.xy; // black knight: half a turn
    return q;
}

// Scene distance; id = -1 nothing, 0 board, 1 + square for a piece.
float map(vec3 p, out int id) {
    vec3 bq = abs(p - vec3(0.0, 0.0, -0.15)) - vec3(BOARD, BOARD, 0.15);
    float d = length(max(bq, 0.0)) + min(max(bq.x, max(bq.y, bq.z)), 0.0);
    id = 0;
    // with every piece drawn from its mesh only the board is traced here; the
    // per-square step bound below would only slow every oblique ray down
    if (u_traced == 0) return d;
    // pieces live strictly inside their own square: evaluate the one under p and
    // bound the step by the distance to its edge (or to the grid, or to the top)
    float bound = max(p.z - TOP, max(abs(p.x), abs(p.y)) - 4.0);
    if (bound <= 0.0) {
        ivec2 c = clamp(ivec2(floor(p.xy + 4.0)), ivec2(0), ivec2(7));
        int sq = c.y * 8 + c.x;
        vec2 cc = vec2(c) - 3.5;
        float edge = 0.5 - max(abs(p.x - cc.x), abs(p.y - cc.y));
        bound = max(edge, 0.0) + 0.02;
        int code = u_board[sq];
        if (code != 0 && u_meshed[(code & 7) - 1 + (code >= 8 ? 6 : 0)] == 0) {
            float dp = pieceDist(code & 7, local(p, sq, code));
            if (dp < d && dp < bound) { id = 1 + sq; return dp; }
        }
    }
    if (bound < d) { id = -1; return bound; }
    return d;
}

float mapId(vec3 p) { int i; return map(p, i); }

// Central differences over six probes in a loop that runs to a uniform, so the
// field is compiled once here instead of six times.
vec3 normalAt(vec3 p) {
    vec3 g = vec3(0.0);
    for (int k = 0; k < u_six; k++) {
        float s = (k & 1) == 0 ? 1.0 : -1.0;
        vec3 o = vec3(0.0);
        o[k >> 1] = 1e-3 * s;
        g[k >> 1] += s * mapId(p + o);
    }
    return normalize(g);
}

// The same for one piece on its own (the inside of a glass piece).
vec3 pieceNormal(int kind, vec3 q, int sq, int code) {
    vec3 g = vec3(0.0);
    for (int k = 0; k < u_six; k++) {
        float s = (k & 1) == 0 ? 1.0 : -1.0;
        vec3 o = vec3(0.0);
        o[k >> 1] = 1e-3 * s;
        g[k >> 1] += s * pieceDist(kind, local(q + o, sq, code));
    }
    return normalize(g);
}

// Where the ray meets the scene's box; t range or (1, 0) on a miss.
vec2 sceneBox(vec3 ro, vec3 rd) {
    vec3 lo = vec3(-BOARD, -BOARD, -0.3), hi = vec3(BOARD, BOARD, TOP + 0.05);
    vec3 inv = 1.0 / rd;
    vec3 t0 = (lo - ro) * inv, t1 = (hi - ro) * inv;
    vec3 tn = min(t0, t1), tf = max(t0, t1);
    return vec2(max(max(tn.x, tn.y), max(tn.z, 0.0)), min(tf.x, min(tf.y, tf.z)));
}

// Conservative sphere tracing: the field is not metric (smooth union, ellipsoid),
// so each step takes 0.9 of the reported distance.
bool trace(vec3 ro, vec3 rd, float eps, out vec3 hit, out int id) {
    vec2 tr = sceneBox(ro, rd);
    id = -1;
    if (tr.x > tr.y) return false;
    float t = tr.x;
    for (int i = 0; i < u_steps; i++) {
        if (t > tr.y) break;
        vec3 p = ro + rd * t;
        int k;
        float d = map(p, k);
        if (d < eps && k >= 0) { hit = p; id = k; return true; }
        t += max(d * 0.9, eps * 0.5);
    }
    return false;
}

// Shading without further rays: what a reflection or a refraction sees.
vec3 shadeFlat(vec3 p, int id, vec3 rd) {
    vec3 n = normalAt(p);
    if (id == 0) return boardColor(p) * diffuse(n);
    int side = u_board[id - 1] >= 8 ? 1 : 0;
    float c = clamp(dot(-rd, n), 0.0, 1.0);
    vec3 r = reflect(rd, n);
    if (u_mode[side] == 0) return schlick3(u_color[side], c) * env(r);
    if (u_mode[side] == 2) return mix(u_color[side] * diffuse(n), env(r), schlick(u_f0[side], c));
    return mix(seen(p, rd) * exp(-u_absorb[side] * 0.4), env(r), schlick(u_f0[side], c));
}

// The colour at the primary hit is `base + sum(w[j] * what ray j sees)`: the
// shading below only sets up the base term and at most two secondary rays (a
// reflection, a transmission), and main() traces them in ONE loop. Each piece
// of the field is therefore compiled a handful of times, not once per ray kind
// per material.
struct Shade {
    vec3 base;
    float alpha;
    int rays;
    vec3 o[2];
    vec3 d[2];
    vec3 w[2];
};

Shade shadePiece(vec3 p, int id, vec3 rd, float eps) {
    Shade s;
    s.alpha = 1.0;
    s.rays = 1;
    int sq = id - 1;
    int code = u_board[sq];
    int side = code >= 8 ? 1 : 0;
    vec3 n = normalAt(p);
    float c = clamp(dot(-rd, n), 0.0, 1.0);
    vec3 r = reflect(rd, n);
    s.o[0] = p + n * eps * 3.0;
    s.d[0] = r;
    s.o[1] = s.o[0];
    s.d[1] = r;
    s.w[1] = vec3(0.0);
    vec3 hl = vec3(pow(max(dot(r, u_light), 0.0), 80.0) * 2.0);
    if (u_mode[side] == 0) {
        // conductor: coloured reflectance, no transmission
        vec3 f = schlick3(u_color[side], c);
        s.base = f * hl;
        s.w[0] = f;
        return s;
    }
    float F = schlick(u_f0[side], c);
    s.w[0] = vec3(F);
    if (u_mode[side] == 2) {
        s.base = u_color[side] * diffuse(n) * (1.0 - F) + hl * F;
        return s;
    }
    // glass: in through the surface, march the inside of this piece, out again
    float eta = u_ior[side];
    vec3 t = refract(rd, n, 1.0 / eta);
    int kind = code & 7;
    vec3 q = p - n * eps * 3.0;
    float path = 0.0;
    for (int i = 0; i < u_inner; i++) {
        float d = -pieceDist(kind, local(q, sq, code));
        if (d < eps) break;
        q += t * max(d * 0.9, eps * 0.5);
        path += max(d * 0.9, eps * 0.5);
    }
    // the outward normal where the ray leaves
    vec3 n2 = pieceNormal(kind, q, sq, code);
    vec3 out_ = refract(t, -n2, eta);
    if (dot(out_, out_) == 0.0) {
        // total internal reflection: one bounce inside, then leave toward the environment
        out_ = reflect(t, -n2);
        s.base = seen(q, out_) * exp(-u_absorb[side] * (path + 0.3)) * (1.0 - F) + hl * F;
        return s;
    }
    s.base = hl * F;
    s.rays = 2;
    s.o[1] = q + n2 * eps * 3.0;
    s.d[1] = out_;
    s.w[1] = exp(-u_absorb[side] * path) * (1.0 - F);
    return s;
}

// The board's top: base * (1 - refl) + refl * reflection. Pass 1 returns the
// reflection term with refl as alpha (blended against the mirrored meshes), pass
// 2 the base term, pass 0 both.
Shade shadeBoard(vec3 p, vec3 rd, float eps) {
    Shade s;
    s.alpha = 1.0;
    s.rays = 0;
    s.base = vec3(0.0);
    vec3 n = vec3(0.0, 0.0, 1.0);
    vec3 base = boardColor(p);
    bool top = p.z >= -1e-3 && max(abs(p.x), abs(p.y)) <= 4.0;
    if (!top) {
        if (u_pass == 1) s.alpha = 0.0;
        else s.base = base * diffuse(normalAt(p));
        return s;
    }
    float c = clamp(dot(-rd, n), 0.0, 1.0);
    if (u_reflect == 0) {
        // matte: no reflection term, so pass 1 adds nothing
        if (u_pass == 1) s.alpha = 0.0;
        else s.base = base * diffuse(n);
        return s;
    }
    // polished: a mirror-like floor of reflectance plus Fresnel
    float refl = 0.22 + 0.78 * schlick(0.04, c);
    vec3 lit = base * diffuse(n) * (1.0 - refl);
    if (u_pass == 2) {
        s.base = lit;
        return s;
    }
    s.rays = 1;
    s.o[0] = p + n * eps * 3.0;
    s.d[0] = reflect(rd, n);
    s.w[0] = vec3(refl);
    if (u_pass == 1) s.alpha = refl;
    else s.base = lit;
    return s;
}

void main() {
    float k = min(u_view.x / (u_window.y - u_window.x), u_view.y / (u_window.w - u_window.z));
    vec2 mid = vec2(u_window.x + u_window.y, u_window.z + u_window.w) * 0.5;
    vec2 sp = mid + (gl_FragCoord.xy - u_view * 0.5) / k;
    vec3 ro = u_right * sp.x + u_up * sp.y - u_fwd * 30.0;
    vec3 rd = u_fwd;
    float eps = 0.5 / k;
    vec3 hit; int id;
    if (!trace(ro, rd, eps, hit, id)) {
        outColor = u_pass == 1 ? vec4(0.0) : vec4(env(vec3(0.0, 0.0, 1.0)) * 0.35, 1.0);
        return;
    }
    if (u_pass == 1 && id != 0) { outColor = vec4(0.0); return; }
    Shade s;
    if (id == 0) s = shadeBoard(hit, rd, eps);
    else s = shadePiece(hit, id, rd, eps);
    vec3 col = s.base;
    for (int j = 0; j < s.rays; j++) {
        vec3 h; int kk;
        vec3 seenC = trace(s.o[j], s.d[j], eps, h, kk) ? shadeFlat(h, kk, s.d[j]) : env(s.d[j]);
        col += s.w[j] * seenC;
    }
    // linear output: the blit pass encodes for display
    outColor = vec4(col, s.alpha);
}
