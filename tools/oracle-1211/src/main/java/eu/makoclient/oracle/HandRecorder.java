package eu.makoclient.oracle;

import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;

/** The matrix the client puts the first-person item at, frame by frame, before the item's own display transform. */
public final class HandRecorder {
	private static final List<Map<String, Object>> FRAMES = new ArrayList<>();

	private HandRecorder() {
	}

	public static void frame(LivingEntity entity, ItemStack stack, ItemDisplayContext context, PoseStack pose) {
		if (!context.firstPerson() || FRAMES.size() >= 256) {
			return;
		}
		Map<String, Object> frame = new LinkedHashMap<>();
		frame.put("context", context.name());
		frame.put("item", stack.getItem().toString());
		frame.put("used", entity.getTicksUsingItem());
		frame.put("partial", Minecraft.getInstance().getDeltaTracker().getGameTimeDeltaPartialTick(false));
		float[] matrix = pose.last().pose().get(new float[16]);
		List<Float> columns = new ArrayList<>(16);
		for (float value : matrix) {
			columns.add(value);
		}
		frame.put("matrix", columns);
		FRAMES.add(frame);
	}

	static List<Map<String, Object>> take() {
		List<Map<String, Object>> taken = new ArrayList<>(FRAMES);
		FRAMES.clear();
		return taken;
	}
}
