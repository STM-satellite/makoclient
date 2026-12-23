#version 120
uniform sampler2D colortex0;
uniform sampler2D colortex1;
uniform sampler2D colortex2;
void main() {
    vec2 uv = gl_TexCoord[0].xy;
    gl_FragColor = texture2D(colortex0, uv) + texture2D(colortex1, uv) + texture2D(colortex2, uv);
}
