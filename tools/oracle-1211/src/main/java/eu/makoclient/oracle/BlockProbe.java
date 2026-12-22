package eu.makoclient.oracle;

import java.lang.reflect.RecordComponent;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.util.RandomSource;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.SupportType;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.CollisionContext;

/**
 * What the real client answers about every block state: its outline boxes without the position
 * offset, which faces can carry something, the offset and random seed at sample positions, and the
 * model variant it picks at sample positions for blocks that have more than one.
 */
final class BlockProbe {
	private BlockProbe() {
	}

	private static List<BlockPos> positions() {
		List<BlockPos> out = new ArrayList<>();
		java.util.Random random = new java.util.Random(1211L);
		out.add(BlockPos.ZERO);
		for (int x = -2; x <= 2; x++) {
			for (int z = -2; z <= 2; z++) {
				out.add(new BlockPos(x, 4, z));
			}
		}
		for (int i = 0; i < 200; i++) {
			out.add(new BlockPos(random.nextInt(4_000_001) - 2_000_000, random.nextInt(384) - 64,
					random.nextInt(4_000_001) - 2_000_000));
		}
		return out;
	}

	static Map<String, Object> run(Minecraft mc) {
		List<BlockPos> positions = positions();
		Map<String, Integer> shapes = new LinkedHashMap<>();
		List<String> states = new ArrayList<>();
		Map<String, Object> offsets = new LinkedHashMap<>();
		Map<String, Object> variants = new LinkedHashMap<>();
		List<String> holding = new ArrayList<>();
		ItemStack held = mc.player.getMainHandItem().copy();
		for (BlockState state : Block.BLOCK_STATE_REGISTRY) {
			BlockPos zero = BlockPos.ZERO;
			Vec3 offset = state.getOffset(zero);
			StringBuilder boxes = new StringBuilder();
			for (AABB box : state.getShape(EmptyBlockGetter.INSTANCE, zero, CollisionContext.empty()).toAabbs()) {
				boxes.append(box.minX - offset.x).append(',').append(box.minY - offset.y).append(',')
						.append(box.minZ - offset.z).append(',').append(box.maxX - offset.x).append(',')
						.append(box.maxY - offset.y).append(',').append(box.maxZ - offset.z).append(';');
			}
			int shape = shapes.computeIfAbsent(boxes.toString(), k -> shapes.size());
			int sturdy = 0;
			int bit = 0;
			for (SupportType support : new SupportType[] {SupportType.FULL, SupportType.CENTER, SupportType.RIGID}) {
				for (Direction direction : Direction.values()) {
					if (state.isFaceSturdy(EmptyBlockGetter.INSTANCE, zero, direction, support)) {
						sturdy |= 1 << bit;
					}
					bit++;
				}
			}
			String name = BuiltInRegistries.BLOCK.getKey(state.getBlock()).getPath();
			states.add(Block.getId(state) + " " + shape + " " + sturdy + " " + (state.hasOffsetFunction() ? 1 : 0)
					+ " " + (state.canBeReplaced() ? 1 : 0) + " " + state);
			for (String item : new String[] {"light", "scaffolding", "barrier", "string"}) {
				mc.player.setItemInHand(InteractionHand.MAIN_HAND,
						new ItemStack(BuiltInRegistries.ITEM.getValue(Identifier.parse("minecraft:" + item))));
				StringBuilder other = new StringBuilder();
				for (AABB box : state.getShape(EmptyBlockGetter.INSTANCE, zero, CollisionContext.of(mc.player)).toAabbs()) {
					other.append(box.minX - offset.x).append(',').append(box.minY - offset.y).append(',')
							.append(box.minZ - offset.z).append(',').append(box.maxX - offset.x).append(',')
							.append(box.maxY - offset.y).append(',').append(box.maxZ - offset.z).append(';');
				}
				if (!other.toString().equals(boxes.toString())) {
					holding.add(item + " " + Block.getId(state) + " "
							+ shapes.computeIfAbsent(other.toString(), k -> shapes.size()));
				}
			}
			if (state == state.getBlock().defaultBlockState()) {
				if (state.hasOffsetFunction()) {
					List<String> at = new ArrayList<>();
					for (BlockPos pos : positions) {
						Vec3 value = state.getOffset(pos);
						at.add(value.x + " " + value.y + " " + value.z);
					}
					offsets.put(name, at);
				}
				Map<String, Object> model = variants(mc, state, positions);
				if (model != null) {
					variants.put(name, model);
				}
			}
		}
		mc.player.setItemInHand(InteractionHand.MAIN_HAND, held);
		List<String> seeds = new ArrayList<>();
		BlockState stone = net.minecraft.world.level.block.Blocks.STONE.defaultBlockState();
		for (BlockPos pos : positions) {
			seeds.add(pos.getX() + " " + pos.getY() + " " + pos.getZ() + " " + stone.getSeed(pos));
		}
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("shapes", new ArrayList<>(shapes.keySet()));
		out.put("states", states);
		out.put("seeds", seeds);
		out.put("offsets", offsets);
		out.put("variants", variants);
		out.put("holding", holding);
		return out;
	}

	private static Map<String, Object> variants(Minecraft mc, BlockState state, List<BlockPos> positions) {
		Map<String, Integer> seen = new LinkedHashMap<>();
		List<Integer> picks = new ArrayList<>();
		RandomSource random = RandomSource.create();
		for (BlockPos pos : positions) {
			random.setSeed(state.getSeed(pos));
			List<Object> parts = new ArrayList<>(mc.getBlockRenderer().getBlockModel(state).collectParts(random));
			StringBuilder quads = new StringBuilder();
			for (Object part : parts) {
				var typed = (net.minecraft.client.renderer.block.model.BlockModelPart) part;
				for (Direction direction : new Direction[] {Direction.DOWN, Direction.UP, Direction.NORTH,
						Direction.SOUTH, Direction.WEST, Direction.EAST, null}) {
					for (Object quad : typed.getQuads(direction)) {
						quads.append(direction).append(' ').append(describe(quad)).append('|');
					}
				}
			}
			picks.add(seen.computeIfAbsent(quads.toString(), k -> seen.size()));
		}
		if (seen.size() < 2) {
			return null;
		}
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("quads", new ArrayList<>(seen.keySet()));
		out.put("picks", picks);
		return out;
	}

	private static String describe(Object quad) {
		StringBuilder out = new StringBuilder();
		for (RecordComponent component : quad.getClass().getRecordComponents()) {
			try {
				component.getAccessor().setAccessible(true);
				Object value = component.getAccessor().invoke(quad);
				if (value instanceof net.minecraft.client.renderer.texture.TextureAtlasSprite sprite) {
					value = "sprite:" + sprite.contents().name() + " " + sprite.getU0() + " " + sprite.getU1() + " "
							+ sprite.getV0() + " " + sprite.getV1();
				}
				out.append(component.getName()).append('=').append(value).append(' ');
			} catch (ReflectiveOperationException e) {
				throw new IllegalStateException(e);
			}
		}
		return out.toString();
	}
}
