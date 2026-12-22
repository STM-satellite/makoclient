package eu.makoclient.oracle;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.core.Direction;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.AABB;

/**
 * What the real client's light engine asks of every block state: the light it gives, how much it
 * dims, whether sky light falls through it, and the shapes of the faces that stop light.
 */
final class LightTableProbe {
	private LightTableProbe() {
	}

	/** One line per state: id, emission, dampening, sky falls through, then six face shapes. */
	static Map<String, Object> run() {
		Map<String, Integer> shapes = new LinkedHashMap<>();
		shapes.put("", 0);
		List<String> states = new ArrayList<>();
		for (BlockState state : Block.BLOCK_STATE_REGISTRY) {
			StringBuilder line = new StringBuilder();
			line.append(Block.getId(state)).append(' ').append(state.getLightEmission()).append(' ')
					.append(state.getLightBlock()).append(' ').append(state.propagatesSkylightDown() ? 1 : 0);
			boolean shaped = state.canOcclude() && state.useShapeForLightOcclusion();
			for (Direction direction : Direction.values()) {
				StringBuilder boxes = new StringBuilder();
				if (shaped) {
					for (AABB box : state.getFaceOcclusionShape(direction).toAabbs()) {
						boxes.append(box.minX).append(',').append(box.minY).append(',').append(box.minZ).append(',')
								.append(box.maxX).append(',').append(box.maxY).append(',').append(box.maxZ).append(';');
					}
				}
				line.append(' ').append(shapes.computeIfAbsent(boxes.toString(), k -> shapes.size()));
			}
			states.add(line.toString());
		}
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("shapes", new ArrayList<>(shapes.keySet()));
		out.put("states", states);
		return out;
	}
}
