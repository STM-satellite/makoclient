#version 120
/* RENDERTARGETS: 3, 1 */
uniform sampler2D colortex0;
uniform float exposure;
void main() {
    vec4 color = texture2D(colortex0, gl_TexCoord[0].xy);
    gl_FragData[0] = vec4(color.rgb * exposure, color.a);
    gl_FragData[1] = vec4(color.g);
}
