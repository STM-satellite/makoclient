#version 120
/* DRAWBUFFERS:0 */
uniform sampler2D gcolor;
uniform sampler2D gnormal;
uniform sampler2D shadowtex0;
void main() {
    vec2 uv = gl_TexCoord[0].st;
    float light = texture2D(gnormal, uv).b * texture2D(shadowtex0, uv).r;
    gl_FragData[0] = texture2D(gcolor, uv) * vec4(vec3(light), 1.0);
}
