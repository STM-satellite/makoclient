#version 120
attribute vec4 mc_Entity;
varying vec2 uv;
varying vec4 tint;
void main() {
    gl_Position = ftransform();
    uv = (gl_TextureMatrix[0] * gl_MultiTexCoord0).st;
    tint = gl_Color;
    if (mc_Entity.x == 42.0) tint.r *= 0.6;
}
