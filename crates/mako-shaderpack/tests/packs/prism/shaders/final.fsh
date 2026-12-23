#version 120
#include "/lib/color.glsl"
uniform sampler2D colortex0;
void main() {
    vec3 color = texture2D(colortex0, gl_TexCoord[0].xy).rgb;
    gl_FragColor = vec4(grade(color), 1.0);
}
