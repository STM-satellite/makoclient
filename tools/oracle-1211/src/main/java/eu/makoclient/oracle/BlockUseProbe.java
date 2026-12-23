package eu.makoclient.oracle;

import eu.makoclient.oracle.mixin.MultiPlayerGameModeAccessor;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;

/**
 * Asks the real client what a right click on a block does: every block's default state with every
 * item (and the empty hand) on its north and top faces, and every state of every block with a few
 * items. The call is the one MultiPlayerGameMode makes after it has sent Use Item On. A code is S
 * (the client swings), SS (the server swings), C (consumed, no swing), F (fail) or P (pass), then
 * t and the new state of the clicked cell if it changed, then n and the state that appeared in the
 * cell beside the face ("*" when it is the held item's own block).
 */
final class BlockUseProbe {
	private static final BlockPos AT = new BlockPos(0, 4, 3);
	private static final String[] FEW = {"", "stone", "stick", "shears", "bucket", "water_bucket", "lava_bucket",
			"glass_bottle", "potion", "honeycomb", "flint_and_steel", "fire_charge", "bone_meal", "iron_axe",
			"iron_shovel", "iron_hoe", "white_dye", "ink_sac", "glow_ink_sac", "glowstone", "candle", "apple",
			"bread", "writable_book", "music_disc_cat", "poppy", "oak_sapling", "wheat_seeds", "book", "lead"};

	private BlockUseProbe() {
	}

	static Map<String, Object> run(Minecraft mc) {
		LocalPlayer player = mc.player;
		ItemStack heldMain = player.getMainHandItem().copy();
		ItemStack heldOff = player.getOffhandItem().copy();
		int food = player.getFoodData().getFoodLevel();
		player.getFoodData().setFoodLevel(10);
		player.setItemInHand(InteractionHand.OFF_HAND, ItemStack.EMPTY);
		List<String> names = new ArrayList<>();
		List<ItemStack> stacks = new ArrayList<>();
		names.add("");
		stacks.add(ItemStack.EMPTY);
		for (Item item : BuiltInRegistries.ITEM) {
			ItemStack stack = new ItemStack(item);
			if (!stack.isEmpty()) {
				names.add(BuiltInRegistries.ITEM.getKey(item).getPath());
				stacks.add(stack);
			}
		}
		List<ItemStack> few = new ArrayList<>();
		List<String> fewNames = new ArrayList<>();
		for (String name : FEW) {
			fewNames.add(name);
			few.add(name.isEmpty() ? ItemStack.EMPTY
					: new ItemStack(BuiltInRegistries.ITEM.getValue(Identifier.parse("minecraft:" + name))));
		}
		BlockState before = mc.level.getBlockState(AT);
		List<String> all = new ArrayList<>();
		for (Block block : BuiltInRegistries.BLOCK) {
			BlockState state = block.defaultBlockState();
			for (Direction face : new Direction[] {Direction.NORTH, Direction.UP}) {
				all.add(line(mc, state, face, stacks));
			}
		}
		List<String> states = new ArrayList<>();
		for (BlockState state : Block.BLOCK_STATE_REGISTRY) {
			states.add(line(mc, state, Direction.NORTH, few));
		}
		mc.level.setBlock(AT, before, 18);
		player.setItemInHand(InteractionHand.MAIN_HAND, heldMain);
		player.setItemInHand(InteractionHand.OFF_HAND, heldOff);
		player.getFoodData().setFoodLevel(food);
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("items", names);
		out.put("few", fewNames);
		out.put("blocks", all);
		out.put("states", states);
		return out;
	}

	/** "state|face|the most common code|code index,index;code index": the items by their code. */
	private static String line(Minecraft mc, BlockState state, Direction face, List<ItemStack> stacks) {
		Map<String, List<Integer>> codes = new LinkedHashMap<>();
		for (int i = 0; i < stacks.size(); i++) {
			codes.computeIfAbsent(click(mc, state, face, stacks.get(i)), k -> new ArrayList<>()).add(i);
		}
		String common = "";
		int most = -1;
		for (Map.Entry<String, List<Integer>> code : codes.entrySet()) {
			if (code.getValue().size() > most) {
				common = code.getKey();
				most = code.getValue().size();
			}
		}
		StringBuilder line = new StringBuilder().append(Block.getId(state)).append('|').append(face.getName())
				.append('|').append(common).append('|');
		for (Map.Entry<String, List<Integer>> code : codes.entrySet()) {
			if (!code.getKey().equals(common)) {
				line.append(code.getKey());
				char separator = ' ';
				for (int index : code.getValue()) {
					line.append(separator).append(index);
					separator = ',';
				}
				line.append(';');
			}
		}
		return line.toString();
	}

	private static String click(Minecraft mc, BlockState state, Direction face, ItemStack stack) {
		LocalPlayer player = mc.player;
		BlockPos beside = AT.relative(face);
		BlockState air = Blocks.AIR.defaultBlockState();
		mc.level.setBlock(AT, state, 18);
		mc.level.setBlock(beside, air, 18);
		player.setItemInHand(InteractionHand.MAIN_HAND, stack.copy());
		Vec3 point = Vec3.atCenterOf(AT).add(face.getStepX() * 0.5, face.getStepY() * 0.5, face.getStepZ() * 0.5);
		String code;
		try {
			InteractionResult result = ((MultiPlayerGameModeAccessor) mc.gameMode)
					.makoUseOn(player, InteractionHand.MAIN_HAND, new BlockHitResult(point, face, AT, false));
			if (result instanceof InteractionResult.Success success) {
				code = switch (success.swingSource()) {
					case CLIENT -> "S";
					case SERVER -> "SS";
					case NONE -> "C";
				};
			} else {
				code = result instanceof InteractionResult.Fail ? "F" : "P";
			}
			BlockState now = mc.level.getBlockState(AT);
			if (now != state) {
				code += "t" + Block.getId(now);
			}
			BlockState next = mc.level.getBlockState(beside);
			if (next != air) {
				code += next.getBlock() == Block.byItem(stack.getItem()) ? "n*" : "n" + Block.getId(next);
			}
		} catch (RuntimeException e) {
			code = "E";
		}
		mc.level.setBlock(beside, air, 18);
		if (player.hasContainerOpen() || mc.screen != null) {
			mc.setScreen(null);
		}
		return code;
	}
}
