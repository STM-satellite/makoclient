package eu.makoclient.oracle;

import net.minecraft.client.model.geom.ModelLayers;
import net.minecraft.client.model.object.equipment.ElytraModel;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import com.mojang.blaze3d.textures.GpuTexture;
import com.mojang.blaze3d.vertex.PoseStack;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.WeakHashMap;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.Model;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.rendertype.TextureTransform;
import net.minecraft.client.renderer.texture.TextureAtlas;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Util;
import net.minecraft.client.renderer.block.MovingBlockRenderState;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.level.block.state.BlockState;
import org.joml.Matrix4f;

/**
 * The pose of every living entity's model as the client draws it: the plain values of its render
 * state, every named part's offset and rotation after the model's animation, and the matrix the
 * model is drawn at.
 */
public final class ModelRecorder {
	/** Records kept per entity in one scenario. */
	private static final int PER_ENTITY = 600;

	private record Seen(int id, String type, float partial) {
	}

	private static final Map<LivingEntityRenderState, Seen> STATES = new WeakHashMap<>();
	private static final List<Map<String, Object>> FRAMES = new ArrayList<>();
	private static final Map<Integer, Integer> COUNTS = new HashMap<>();
	private static final Map<Integer, String> LAST = new HashMap<>();
	private static boolean on;
	/** The blocks and leashes handed to the renderer since the last tick, one of each distinct drawing. */
	private static final Map<String, Map<String, Object>> SUBMITTED = new TreeMap<>();
	private static ElytraModel elytra;

	private ModelRecorder() {
	}

	static void start(boolean record) {
		on = record;
		FRAMES.clear();
		COUNTS.clear();
		LAST.clear();
		SUBMITTED.clear();
	}

	/** A block drawn outside the chunk mesh (entities carry theirs this way). */
	public static void block(BlockState block, PoseStack pose, int light, int overlay) {
		if (on) {
			Map<String, Object> out = new TreeMap<>();
			out.put("block", block.toString());
			out.put("light", light);
			out.put("overlay", overlay);
			submitted("block", out, pose);
		}
	}

	public static void movingBlock(MovingBlockRenderState state, PoseStack pose) {
		if (on) {
			Map<String, Object> out = new TreeMap<>();
			out.put("block", state.blockState.toString());
			out.put("pos", state.blockPos.toShortString());
			out.put("seed_pos", state.randomSeedPos.toShortString());
			submitted("moving_block", out, pose);
		}
	}

	public static void leash(EntityRenderState.LeashState leash, PoseStack pose) {
		if (on) {
			Map<String, Object> out = new TreeMap<>();
			out.put("offset", leash.offset.toString());
			out.put("start", leash.start.toString());
			out.put("end", leash.end.toString());
			out.put("block_light", List.of(leash.startBlockLight, leash.endBlockLight));
			out.put("sky_light", List.of(leash.startSkyLight, leash.endSkyLight));
			out.put("slack", leash.slack);
			submitted("leash", out, pose);
		}
	}

	private static void submitted(String kind, Map<String, Object> out, PoseStack pose) {
		out.put("kind", kind);
		out.put("matrix", columns(pose.last().pose()));
		if (SUBMITTED.size() < PER_ENTITY) {
			SUBMITTED.put(out.toString(), out);
		}
	}

	static List<Map<String, Object>> takeSubmitted() {
		List<Map<String, Object>> taken = new ArrayList<>(SUBMITTED.values());
		SUBMITTED.clear();
		return taken;
	}

	public static void extracted(LivingEntity entity, LivingEntityRenderState state, float partial) {
		if (on) {
			STATES.put(state, new Seen(entity.getId(),
					BuiltInRegistries.ENTITY_TYPE.getKey(entity.getType()).toString(), partial));
		}
	}

	@SuppressWarnings("unchecked")
	public static void drawn(LivingEntityRenderState state, Model<?> model, PoseStack pose) {
		Seen seen = on ? STATES.get(state) : null;
		if (seen == null || COUNTS.getOrDefault(seen.id, 0) >= PER_ENTITY) {
			return;
		}
		String moment = state.ageInTicks + " " + seen.partial;
		if (moment.equals(LAST.put(seen.id, moment))) {
			return;
		}
		COUNTS.merge(seen.id, 1, Integer::sum);
		model.resetPose();
		((Model<LivingEntityRenderState>) model).setupAnim(state);
		Map<String, Object> frame = new TreeMap<>();
		frame.put("id", seen.id);
		frame.put("type", seen.type);
		frame.put("partial", round(seen.partial));
		frame.put("model", model.getClass().getSimpleName());
		frame.put("state", values(state));
		Map<String, Object> parts = new TreeMap<>();
		parts(model.root(), "", parts);
		frame.put("parts", parts);
		if (state instanceof HumanoidRenderState humanoid) {
			frame.put("wings", wings(humanoid));
		}
		frame.put("matrix", columns(pose.last().pose()));
		FRAMES.add(frame);
	}

	/** The elytra's two wings as its model poses them for this state, worn or not. */
	private static Map<String, Object> wings(HumanoidRenderState state) {
		if (elytra == null) {
			elytra = new ElytraModel(Minecraft.getInstance().getEntityModels().bakeLayer(ModelLayers.ELYTRA));
		}
		elytra.resetPose();
		elytra.setupAnim(state);
		Map<String, Object> out = new TreeMap<>();
		parts(elytra.root(), "", out);
		return out;
	}

	static List<Map<String, Object>> take() {
		List<Map<String, Object>> taken = new ArrayList<>(FRAMES);
		FRAMES.clear();
		return taken;
	}

	/** The texture matrices the enchantment glint is drawn with now, and the clock that moves them. */
	static Map<String, Object> glint(double speed) {
		Map<String, Object> out = new TreeMap<>();
		out.put("speed", speed);
		out.put("millis", Util.getMillis());
		out.put("item", columns(TextureTransform.GLINT_TEXTURING.getMatrix()));
		out.put("entity", columns(TextureTransform.ENTITY_GLINT_TEXTURING.getMatrix()));
		out.put("armor", columns(TextureTransform.ARMOR_ENTITY_GLINT_TEXTURING.getMatrix()));
		out.put("millis_after", Util.getMillis());
		out.put("item_atlas", size(TextureAtlas.LOCATION_ITEMS));
		out.put("block_atlas", size(TextureAtlas.LOCATION_BLOCKS));
		return out;
	}

	private static List<Integer> size(Identifier atlas) {
		GpuTexture texture = Minecraft.getInstance().getTextureManager().getTexture(atlas).getTexture();
		return List.of(texture.getWidth(0), texture.getHeight(0));
	}

	private static List<Double> columns(Matrix4f matrix) {
		List<Double> out = new ArrayList<>(16);
		for (float value : matrix.get(new float[16])) {
			out.add(Math.round(value * 1e6) / 1e6);
		}
		return out;
	}

	private static double round(double value) {
		return Double.isFinite(value) ? Math.round(value * 1e4) / 1e4 : 0.0;
	}

	private static Map<String, Object> values(Object state) {
		Map<String, Object> out = new TreeMap<>();
		for (Class<?> type = state.getClass(); type != Object.class; type = type.getSuperclass()) {
			for (Field field : type.getDeclaredFields()) {
				if (Modifier.isStatic(field.getModifiers())) {
					continue;
				}
				try {
					field.setAccessible(true);
					Object value = field.get(state);
					if (value instanceof Float || value instanceof Double) {
						out.put(field.getName(), round(((Number) value).doubleValue()));
					} else if (value instanceof Number || value instanceof Boolean) {
						out.put(field.getName(), value);
					} else if (value instanceof Enum<?> constant) {
						out.put(field.getName(), constant.name());
					}
				} catch (ReflectiveOperationException e) {
					throw new IllegalStateException("cannot read " + field.getName(), e);
				}
			}
		}
		return out;
	}

	/** Every part under `part` by its path: x, y, z, xRot, yRot, zRot, then 0 when hidden. */
	private static void parts(ModelPart part, String path, Map<String, Object> out) {
		try {
			Field field = ModelPart.class.getDeclaredField("children");
			field.setAccessible(true);
			for (Map.Entry<?, ?> child : ((Map<?, ?>) field.get(part)).entrySet()) {
				ModelPart next = (ModelPart) child.getValue();
				String name = path.isEmpty() ? (String) child.getKey() : path + "/" + child.getKey();
				List<Double> numbers = new ArrayList<>(7);
				for (float value : new float[] {next.x, next.y, next.z, next.xRot, next.yRot, next.zRot}) {
					numbers.add(round(value));
				}
				if (!next.visible) {
					numbers.add(0.0);
				}
				out.put(name, numbers);
				parts(next, name, out);
			}
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot read the model parts", e);
		}
	}
}
