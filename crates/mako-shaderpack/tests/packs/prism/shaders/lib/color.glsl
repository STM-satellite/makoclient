#include "options.glsl"
vec3 grade(vec3 color) {
#ifdef TINT
#if LEVEL == 2
    return color * vec3(GAIN, 1.0, GAIN);
#else
    return color * GAIN;
#endif
#else
    return color;
#endif
}
