#version 300 es
// Linear scene -> display (gamma 2.2).
precision highp float;
uniform sampler2D u_scene;
out vec4 outColor;
void main() {
    vec3 c = texelFetch(u_scene, ivec2(gl_FragCoord.xy), 0).rgb;
    outColor = vec4(pow(clamp(c, 0.0, 1.0), vec3(1.0 / 2.2)), 1.0);
}
