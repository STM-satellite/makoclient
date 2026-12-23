#version 120
uniform sampler2D colortex0;
void main() {
    vec4 color = texture2D(colortex0, gl_TexCoord[0].xy);
    gl_FragData[0] = color * 2;
}
