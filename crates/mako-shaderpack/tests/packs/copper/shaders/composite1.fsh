#version 120
/* DRAWBUFFERS:0 */
uniform sampler2D colortex3;
void main() {
    gl_FragData[0] = sqrt(texture2D(colortex3, gl_TexCoord[0].st));
}
