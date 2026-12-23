#version 120
/* DRAWBUFFERS:02 */
const int colortex2Format = RGBA16F;
const bool colortex2Clear = false;
uniform sampler2D texture;
uniform sampler2D normals;
uniform sampler2D specular;
varying vec2 uv;
varying vec4 tint;
void main() {
    gl_FragData[0] = texture2D(texture, uv) * tint;
    gl_FragData[1] = vec4(texture2D(normals, uv).rgb, texture2D(specular, uv).r);
}
