# End sky fit (unfinished)

Scripts that fit layers of the game's `textures/entity/end_portal.png` to a frame of the End sky recorded from the real 1.21.11 client (oracle run 50950958163). No Mojang files are stored here: pass the frame and the client jar.

    python3 fit2.py FRAME.png CLIENT.jar   # an unturned layer
    python3 tri.py FRAME.png CLIENT.jar    # turned, scaled or flipped layers (star triangles)

Found so far, frame `end_100`, 854x480:

- Layer 1: not turned, image flipped vertically, 4.395 px a texel across and 2.47 px down (0.759 repeats over the screen), offset (252, 48) texels. All 26 clearest stars match the texture.
- Layer 2: mirrored, turned 284 degrees, scale 1.0 (2668 matching triangles against about 85 for noise). Not checked by laying it over the frame.

Not done: the other layers, each layer's colour and movement over time, an additive pass in the UI renderer.
