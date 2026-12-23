package eu.makoclient.oracle;

import io.netty.buffer.Unpooled;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import net.minecraft.client.Minecraft;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.chat.Component;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.PacketFlow;
import net.minecraft.network.protocol.common.ClientboundDisconnectPacket;
import net.minecraft.network.protocol.common.ClientboundKeepAlivePacket;
import net.minecraft.network.protocol.common.ClientboundPingPacket;
import net.minecraft.network.protocol.common.ClientboundResourcePackPopPacket;
import net.minecraft.network.protocol.common.ClientboundResourcePackPushPacket;
import net.minecraft.network.protocol.common.ClientboundStoreCookiePacket;
import net.minecraft.network.protocol.common.ClientboundTransferPacket;
import net.minecraft.network.protocol.common.ServerboundKeepAlivePacket;
import net.minecraft.network.protocol.common.ServerboundPongPacket;
import net.minecraft.network.protocol.common.ServerboundResourcePackPacket;
import net.minecraft.network.protocol.cookie.ClientboundCookieRequestPacket;
import net.minecraft.network.protocol.cookie.ServerboundCookieResponsePacket;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.SoundType;
import net.minecraft.world.level.block.state.BlockState;

/**
 * Side recordings that are not part of the per-tick snapshot: every sound the client starts to
 * play, every packet the client receives and sends (with its re-encoded payload), the sound group
 * of every block, and the vanilla encoding of a few packets the integrated server never sends.
 */
public final class Capture {
	/** Packets bigger than this are listed by size only. */
	private static final int MAX_WIRE = 6000;

	private static final List<Map<String, Object>> SOUNDS = Collections.synchronizedList(new ArrayList<>());
	private static final List<Map<String, Object>> TRAFFIC = Collections.synchronizedList(new ArrayList<>());
	private static volatile boolean recordingSounds;
	private static volatile int tickNow;

	private Capture() {
	}

	public static void recordSounds(boolean on) {
		recordingSounds = on;
		SOUNDS.clear();
	}

	public static void tick(int tick) {
		tickNow = tick;
	}

	public static List<Map<String, Object>> drainSounds() {
		synchronized (SOUNDS) {
			List<Map<String, Object>> out = new ArrayList<>(SOUNDS);
			SOUNDS.clear();
			return out;
		}
	}

	public static List<Map<String, Object>> drainTraffic() {
		synchronized (TRAFFIC) {
			List<Map<String, Object>> out = new ArrayList<>(TRAFFIC);
			TRAFFIC.clear();
			return out;
		}
	}

	public static void sound(SoundInstance sound) {
		if (!recordingSounds) {
			return;
		}
		Map<String, Object> s = new LinkedHashMap<>();
		s.put("id", String.valueOf(call(sound, "getIdentifier", "getLocation")));
		s.put("source", sound.getSource().getName());
		s.put("volume", bits(rawFloat(sound, "volume")));
		s.put("pitch", bits(rawFloat(sound, "pitch")));
		s.put("x", Long.toHexString(Double.doubleToRawLongBits(sound.getX())));
		s.put("y", Long.toHexString(Double.doubleToRawLongBits(sound.getY())));
		s.put("z", Long.toHexString(Double.doubleToRawLongBits(sound.getZ())));
		s.put("relative", sound.isRelative());
		s.put("attenuation", String.valueOf(sound.getAttenuation()));
		s.put("looping", sound.isLooping());
		s.put("delay", sound.getDelay());
		s.put("class", sound.getClass().getSimpleName());
		SOUNDS.add(s);
		LAST.set(s);
	}

	/** A sound queued to start `ticks` ticks from now (the late sounds of far away events). */
	public static void soundQueued(SoundInstance sound, int ticks) {
		sound(sound);
		Map<String, Object> s = LAST.get();
		LAST.remove();
		if (s != null) {
			s.put("queued", ticks);
		}
	}

	private static final ThreadLocal<Map<String, Object>> LAST = new ThreadLocal<>();

	/** After the engine resolved the instance: the sound file it picked, its weight and attenuation distance. */
	public static void soundResolved(SoundInstance sound) {
		Map<String, Object> s = LAST.get();
		LAST.remove();
		if (s == null || !recordingSounds) {
			return;
		}
		try {
			Object picked = sound.getSound();
			if (picked == null) {
				return;
			}
			s.put("file", String.valueOf(call(picked, "getLocation", "getIdentifier")));
			s.put("weight", call(picked, "getWeight"));
			s.put("attenuation_distance", call(picked, "getAttenuationDistance"));
			s.put("stream", call(picked, "shouldStream"));
		} catch (RuntimeException e) {
			s.put("file_error", String.valueOf(e));
		}
	}

	/**
	 * The ints, floats, booleans and set object fields of the music manager, by field name: the
	 * timer between tracks and whether a track is current, as the real client holds them.
	 */
	public static Map<String, Object> musicState(Object manager) {
		Map<String, Object> out = new LinkedHashMap<>();
		for (Field f : manager.getClass().getDeclaredFields()) {
			if (java.lang.reflect.Modifier.isStatic(f.getModifiers())) {
				continue;
			}
			try {
				f.setAccessible(true);
				Object v = f.get(manager);
				if (v instanceof Number || v instanceof Boolean) {
					out.put(f.getName(), v instanceof Float ? bits((Float) v) : v);
				} else if (v instanceof Enum<?> constant) {
					out.put(f.getName(), constant.name());
				} else {
					out.put(f.getName(), v == null ? null : v.getClass().getSimpleName());
					if (v != null && f.getName().toLowerCase().contains("music")) {
						try {
							out.put(f.getName() + "_event", String.valueOf(call(v, "getIdentifier", "getLocation")));
						} catch (RuntimeException e) {
							// not a music record
						}
					}
				}
			} catch (ReflectiveOperationException | RuntimeException e) {
				out.put(f.getName(), "error");
			}
		}
		return out;
	}

	/** Biomes and dimension types encoded with their network codecs, by registry name. */
	public static Map<String, Object> biomeRegistry() {
		Map<String, Object> out = new LinkedHashMap<>();
		var access = Minecraft.getInstance().level.registryAccess();
		out.put("minecraft:worldgen/biome", networkForm(access, net.minecraft.core.registries.Registries.BIOME,
				net.minecraft.world.level.biome.Biome.class));
		out.put("minecraft:dimension_type", networkForm(access, net.minecraft.core.registries.Registries.DIMENSION_TYPE,
				net.minecraft.world.level.dimension.DimensionType.class));
		return out;
	}

	@SuppressWarnings("unchecked")
	private static <T> Map<String, Object> networkForm(net.minecraft.core.RegistryAccess access,
			net.minecraft.resources.ResourceKey<? extends net.minecraft.core.Registry<T>> key, Class<T> type) {
		Map<String, Object> out = new LinkedHashMap<>();
		try {
			var codec = (com.mojang.serialization.Codec<T>) type.getField("NETWORK_CODEC").get(null);
			var ops = access.createSerializationContext(com.mojang.serialization.JsonOps.INSTANCE);
			access.lookupOrThrow(key).listElements().forEach(holder -> out.put(
					String.valueOf(call(holder.key(), "identifier", "location")),
					codec.encodeStart(ops, holder.value()).getOrThrow()));
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
		return out;
	}

	/**
	 * The game's own sounds.json reduced to what the sound logic needs: every event with an entry
	 * that has its own attenuation distance, and every music event with its entries.
	 */
	public static Map<String, Object> soundCatalog() {
		Map<String, Object> out = new LinkedHashMap<>();
		try {
			var stack = Minecraft.getInstance().getResourceManager().getResourceStack(Identifier.parse("minecraft:sounds.json"));
			if (stack.isEmpty()) {
				return out;
			}
			try (java.io.Reader reader = stack.get(0).openAsReader()) {
				com.google.gson.JsonObject root = com.google.gson.JsonParser.parseReader(reader).getAsJsonObject();
				for (Map.Entry<String, com.google.gson.JsonElement> e : root.entrySet()) {
					com.google.gson.JsonObject event = e.getValue().getAsJsonObject();
					boolean keep = e.getKey().startsWith("music.") || e.getKey().startsWith("music_disc.");
					if (event.has("sounds")) {
						for (com.google.gson.JsonElement sound : event.getAsJsonArray("sounds")) {
							if (sound.isJsonObject() && sound.getAsJsonObject().has("attenuation_distance")) {
								keep = true;
							}
						}
					}
					if (keep) {
						out.put(e.getKey(), com.google.gson.JsonParser.parseString(e.getValue().toString()));
					}
				}
			}
		} catch (java.io.IOException | RuntimeException e) {
			out.put("error", String.valueOf(e));
		}
		return out;
	}

	/** A packet the client received (clientbound) in any protocol state. */
	public static void received(Packet<?> packet) {
		if (packet.type().flow() != PacketFlow.CLIENTBOUND) {
			return;
		}
		traffic("clientbound", packet);
	}

	/** A packet the client sent. */
	public static void sent(Packet<?> packet) {
		if (packet.type().flow() != PacketFlow.SERVERBOUND) {
			return;
		}
		traffic("serverbound", packet);
	}

	private static void traffic(String direction, Packet<?> packet) {
		String kind = packet.type().id().toString();
		if (kind.endsWith("level_chunk_with_light") || kind.endsWith("light_update") || kind.endsWith("chunks_biomes")) {
			synchronized (SEEN) {
				if (SEEN.merge(kind, 1, Integer::sum) > 2) {
					return;
				}
			}
		}
		Map<String, Object> p = new LinkedHashMap<>();
		p.put("dir", direction);
		p.put("name", String.valueOf(packet.type().id()));
		p.put("class", packet.getClass().getName());
		p.put("tick", tickNow);
		try {
			String wire = wire(packet);
			if (wire.length() / 2 > MAX_WIRE && !kind.endsWith("update_tags") && !kind.endsWith("update_advancements")
					&& !kind.endsWith("recipe_book_add")) {
				p.put("size", wire.length() / 2);
			} else {
				p.put("wire", wire);
			}
		} catch (RuntimeException | ReflectiveOperationException e) {
			p.put("error", String.valueOf(e));
		}
		TRAFFIC.add(p);
	}

	private static final String[] CODEC_FIELDS = {"STREAM_CODEC", "CONFIG_STREAM_CODEC", "GAMEPLAY_STREAM_CODEC"};
	private static final java.util.Map<String, Integer> SEEN = new java.util.HashMap<>();

	@SuppressWarnings("unchecked")
	public static String wire(Packet<?> packet) throws ReflectiveOperationException {
		RuntimeException last = null;
		for (RegistryAccess registries : registryChoices()) {
			for (String name : CODEC_FIELDS) {
				Field field;
				try {
					field = packet.getClass().getDeclaredField(name);
				} catch (NoSuchFieldException e) {
					continue;
				}
				field.setAccessible(true);
				Object codec = field.get(null);
				try {
					RegistryFriendlyByteBuf buf = new RegistryFriendlyByteBuf(Unpooled.buffer(), registries);
					((StreamCodec<FriendlyByteBuf, Packet<?>>) codec).encode(buf, packet);
					return hex(buf);
				} catch (RuntimeException e) {
					last = e;
				}
			}
		}
		if (last != null) {
			throw last;
		}
		throw new NoSuchFieldException("no stream codec on " + packet.getClass().getName());
	}

	private static List<RegistryAccess> registryChoices() {
		List<RegistryAccess> out = new ArrayList<>();
		Minecraft mc = Minecraft.getInstance();
		if (mc.getConnection() != null) {
			out.add(mc.getConnection().registryAccess());
		}
		MinecraftServer server = mc.getSingleplayerServer();
		if (server != null) {
			out.add(server.registryAccess());
		}
		out.add(RegistryAccess.EMPTY);
		return out;
	}

	private static String hex(FriendlyByteBuf buf) {
		byte[] bytes = new byte[buf.readableBytes()];
		buf.getBytes(buf.readerIndex(), bytes);
		StringBuilder hex = new StringBuilder();
		for (byte b : bytes) {
			hex.append(String.format("%02x", b));
		}
		return hex.toString();
	}

	private static String bits(float value) {
		return Integer.toHexString(Float.floatToRawIntBits(value));
	}

	/** The instance's own volume or pitch: the getters multiply by the not yet resolved sound entry. */
	private static float rawFloat(Object target, String field) {
		for (Class<?> type = target.getClass(); type != null; type = type.getSuperclass()) {
			try {
				Field f = type.getDeclaredField(field);
				f.setAccessible(true);
				return f.getFloat(target);
			} catch (ReflectiveOperationException e) {
				// look in the parent class
			}
		}
		throw new IllegalStateException("no float field " + field + " on " + target.getClass());
	}

	private static Object call(Object target, String... names) {
		for (String name : names) {
			try {
				Method m = target.getClass().getMethod(name);
				m.setAccessible(true);
				return m.invoke(target);
			} catch (ReflectiveOperationException e) {
				// try the next name
			}
		}
		throw new IllegalStateException("none of " + String.join(", ", names) + " on " + target.getClass());
	}

	private static String soundId(Object event) {
		return String.valueOf(call(event, "location", "getLocation", "identifier", "getIdentifier"));
	}

	/** The sound group of every block state: volume, pitch and the five events. */
	public static Map<String, Object> blockSounds() {
		Map<String, Object> out = new LinkedHashMap<>();
		for (Block block : BuiltInRegistries.BLOCK) {
			Set<String> seen = new LinkedHashSet<>();
			List<Map<String, Object>> groups = new ArrayList<>();
			for (BlockState state : block.getStateDefinition().getPossibleStates()) {
				SoundType type = state.getSoundType();
				Map<String, Object> g = new LinkedHashMap<>();
				g.put("volume", bits(type.getVolume()));
				g.put("pitch", bits(type.getPitch()));
				g.put("break", soundId(type.getBreakSound()));
				g.put("step", soundId(type.getStepSound()));
				g.put("place", soundId(type.getPlaceSound()));
				g.put("hit", soundId(type.getHitSound()));
				g.put("fall", soundId(type.getFallSound()));
				if (seen.add(g.toString())) {
					groups.add(g);
				}
			}
			out.put(String.valueOf(BuiltInRegistries.BLOCK.getKey(block)), groups);
		}
		return out;
	}

	/** The sound event registry in the shape of the game's registry report: name and network id. */
	public static Map<String, Object> soundEvents() {
		Map<String, Object> entries = new LinkedHashMap<>();
		for (Object event : BuiltInRegistries.SOUND_EVENT) {
			Map<String, Object> entry = new LinkedHashMap<>();
			entry.put("protocol_id", BuiltInRegistries.SOUND_EVENT.getId((net.minecraft.sounds.SoundEvent) event));
			entries.put(soundId(event), entry);
		}
		Map<String, Object> section = new LinkedHashMap<>();
		section.put("entries", entries);
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("minecraft:sound_event", section);
		return out;
	}

	/** Every entity type's eye height and height, as the running client reports them. */
	public static Map<String, Object> eyeHeights() {
		Map<String, Object> out = new LinkedHashMap<>();
		for (net.minecraft.world.entity.EntityType<?> type : BuiltInRegistries.ENTITY_TYPE) {
			var size = type.getDimensions();
			out.put(String.valueOf(BuiltInRegistries.ENTITY_TYPE.getKey(type)),
					List.of(size.eyeHeight(), size.height()));
		}
		return out;
	}

	/** The particle type registry: name to network id. */
	public static Map<String, Object> particleTypes() {
		Map<String, Object> out = new LinkedHashMap<>();
		for (net.minecraft.core.particles.ParticleType<?> type : BuiltInRegistries.PARTICLE_TYPE) {
			out.put(String.valueOf(BuiltInRegistries.PARTICLE_TYPE.getKey(type)), BuiltInRegistries.PARTICLE_TYPE.getId(type));
		}
		return out;
	}

	/**
	 * Which entity data serializer (network id) each entity type declares, from the static accessors of
	 * an instance's class chain; every entity type of the registry is created in the client world.
	 */
	public static Map<String, Object> dataSerializerUsers() {
		Map<String, Object> out = new LinkedHashMap<>();
		Minecraft mc = Minecraft.getInstance();
		Class<?> serializers = net.minecraft.network.syncher.EntityDataSerializers.class;
		Method idOf = null;
		for (Method m : serializers.getMethods()) {
			if (m.getName().equals("getSerializedId") && m.getParameterCount() == 1) {
				idOf = m;
			}
		}
		Map<String, List<String>> users = new LinkedHashMap<>();
		List<String> failed = new ArrayList<>();
		for (net.minecraft.world.entity.EntityType<?> type : BuiltInRegistries.ENTITY_TYPE) {
			String name = String.valueOf(BuiltInRegistries.ENTITY_TYPE.getKey(type));
			Object entity = null;
			try {
				for (Method m : type.getClass().getMethods()) {
					if (m.getName().equals("create") && m.getParameterCount() == 2
							&& m.getParameterTypes()[0].isAssignableFrom(mc.level.getClass())) {
						entity = m.invoke(type, mc.level, net.minecraft.world.entity.EntitySpawnReason.COMMAND);
						break;
					}
				}
			} catch (ReflectiveOperationException | RuntimeException e) {
				entity = null;
			}
			if (entity == null) {
				failed.add(name);
				continue;
			}
			for (Class<?> k = entity.getClass(); k != null && k != Object.class; k = k.getSuperclass()) {
				for (Field f : k.getDeclaredFields()) {
					if (!java.lang.reflect.Modifier.isStatic(f.getModifiers())
							|| !f.getType().getSimpleName().equals("EntityDataAccessor")) {
						continue;
					}
					try {
						f.setAccessible(true);
						Object accessor = f.get(null);
						Object serializer = accessor.getClass().getMethod("serializer").invoke(accessor);
						Object id = idOf.invoke(null, serializer);
						users.computeIfAbsent(String.valueOf(id), key -> new ArrayList<>()).add(name + ":" + k.getSimpleName() + "." + f.getName());
					} catch (ReflectiveOperationException | RuntimeException e) {
						// skip
					}
				}
			}
		}
		for (Map.Entry<String, List<String>> e : users.entrySet()) {
			out.put(e.getKey(), new LinkedHashSet<>(e.getValue()).size());
		}
		out.put("users_by_serializer", users);
		out.put("not_created", failed);
		return out;
	}

	/** The vanilla encoding of packets the integrated server never sends on its own. */
	public static Map<String, Object> netFixtures() {
		Map<String, Object> out = new LinkedHashMap<>();
		UUID id = new UUID(0x0123456789abcdefL, 0xfedcba9876543210L);
		Identifier key = Identifier.parse("mako:token");
		List<Packet<?>> packets = new ArrayList<>();
		List<String> names = new ArrayList<>();
		add(packets, names, "cb_ping", new ClientboundPingPacket(-123456));
		add(packets, names, "cb_keep_alive", new ClientboundKeepAlivePacket(0x1122334455667788L));
		add(packets, names, "cb_resource_pack_push", new ClientboundResourcePackPushPacket(id,
				"https://example.com/pack.zip", "0123456789abcdef0123456789abcdef01234567", true,
				java.util.Optional.of(Component.literal("Please accept"))));
		add(packets, names, "cb_resource_pack_push_plain", new ClientboundResourcePackPushPacket(id,
				"https://example.com/pack.zip", "", false, java.util.Optional.empty()));
		add(packets, names, "cb_resource_pack_pop", new ClientboundResourcePackPopPacket(java.util.Optional.of(id)));
		add(packets, names, "cb_resource_pack_pop_all", new ClientboundResourcePackPopPacket(java.util.Optional.empty()));
		add(packets, names, "cb_transfer", new ClientboundTransferPacket("play.example.com", 25570));
		add(packets, names, "cb_store_cookie", new ClientboundStoreCookiePacket(key, new byte[] {1, 2, 3, 4}));
		add(packets, names, "cb_cookie_request", new ClientboundCookieRequestPacket(key));
		add(packets, names, "cb_disconnect", new ClientboundDisconnectPacket(Component.literal("Kicked: flying")));
		add(packets, names, "sb_pong", new ServerboundPongPacket(-123456));
		add(packets, names, "sb_keep_alive", new ServerboundKeepAlivePacket(0x1122334455667788L));
		add(packets, names, "sb_cookie_response", new ServerboundCookieResponsePacket(key, new byte[] {9, 8, 7}));
		add(packets, names, "sb_cookie_response_none", new ServerboundCookieResponsePacket(key, null));
		for (ServerboundResourcePackPacket.Action action : ServerboundResourcePackPacket.Action.values()) {
			add(packets, names, "sb_resource_pack_" + action.name().toLowerCase(),
					new ServerboundResourcePackPacket(id, action));
		}
		for (int i = 0; i < packets.size(); i++) {
			try {
				out.put(names.get(i), wire(packets.get(i)));
			} catch (ReflectiveOperationException e) {
				out.put(names.get(i), "error: " + e);
			}
		}
		return out;
	}

	private static void add(List<Packet<?>> packets, List<String> names, String name, Packet<?> packet) {
		names.add(name);
		packets.add(packet);
	}
}
