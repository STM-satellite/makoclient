package eu.makoclient.oracle;

import com.mojang.authlib.GameProfile;
import io.netty.channel.Channel;
import io.netty.channel.embedded.EmbeddedChannel;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.UUID;
import net.minecraft.network.Connection;
import net.minecraft.network.chat.Component;
import net.minecraft.network.PacketListener;
import net.minecraft.network.ProtocolInfo;
import net.minecraft.network.protocol.PacketFlow;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ClientInformation;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.server.network.CommonListenerCookie;

/**
 * A second connected player on the integrated server: a server-side player whose connection is an
 * embedded channel nobody reads. The real client sees an ordinary player entity (Player Info Update,
 * Add Entity, entity data, Animate, Damage Event), which is all the entity state recording needs.
 */
final class FakePlayer {
	private FakePlayer() {
	}

	private static final class QuietConnection extends Connection {
		QuietConnection() {
			super(PacketFlow.SERVERBOUND);
		}

		@Override
		public <T extends PacketListener> void setupInboundProtocol(ProtocolInfo<T> info, T listener) {
		}

		@Override
		public void setReadOnly() {
		}

		@Override
		public void handleDisconnection() {
		}
	}

	/**
	 * A fake player the scenario can give a tab list name and order: a vanilla server never sets them, a
	 * plugin does. The methods are found by name at run time; when they do not exist the trace shows
	 * no display name.
	 */
	static final class Bot extends ServerPlayer {
		Component listName;
		int listOrder;

		Bot(MinecraftServer server, ServerLevel level, GameProfile profile, ClientInformation info) {
			super(server, level, profile, info);
		}

		public Component getTabListDisplayName() {
			return listName;
		}

		public int getTabListOrder() {
			return listOrder;
		}
	}

	static void spawn(MinecraftServer server, Scenario.FakePlayerSpec spec) throws Exception {
		if (spec.count > 0) {
			for (int i = 1; i <= spec.count; i++) {
				spawnOne(server, spec, String.format("%s%02d", spec.name, i));
			}
		} else {
			spawnOne(server, spec, spec.name);
		}
	}

	/** The profile a server in offline mode gives a player of this name. */
	static UUID offlineId(String name) {
		return UUID.nameUUIDFromBytes(("OfflinePlayer:" + name).getBytes(StandardCharsets.UTF_8));
	}

	private static GameProfile profileOf(String name, String skin, boolean slim) throws ReflectiveOperationException {
		UUID id = offlineId(name);
		if (skin == null) {
			return new GameProfile(id, name);
		}
		String json = "{\"textures\":{\"SKIN\":{\"url\":\"http://textures.minecraft.net/texture/" + skin + "\""
				+ (slim ? ",\"metadata\":{\"model\":\"slim\"}" : "") + "}}}";
		String value = java.util.Base64.getEncoder().encodeToString(json.getBytes(StandardCharsets.UTF_8));
		Object property = Class.forName("com.mojang.authlib.properties.Property")
				.getConstructor(String.class, String.class).newInstance("textures", value);
		Class<?> mapClass = Class.forName("com.mojang.authlib.properties.PropertyMap");
		Class<?> multimap = Class.forName("com.google.common.collect.Multimap");
		Object builder = Class.forName("com.google.common.collect.ImmutableMultimap")
				.getMethod("builder").invoke(null);
		builder.getClass().getMethod("put", Object.class, Object.class).invoke(builder, "textures", property);
		Object map = builder.getClass().getMethod("build").invoke(builder);
		Object properties = mapClass.getConstructor(multimap).newInstance(map);
		return (GameProfile) GameProfile.class.getConstructor(UUID.class, String.class, mapClass)
				.newInstance(id, name, properties);
	}

	/** The default client options with the model parts byte replaced (127 is every layer shown). */
	private static ClientInformation informationWith(int layers) throws ReflectiveOperationException {
		ClientInformation base = ClientInformation.createDefault();
		java.lang.reflect.RecordComponent[] parts = ClientInformation.class.getRecordComponents();
		Object[] values = new Object[parts.length];
		Class<?>[] types = new Class<?>[parts.length];
		for (int i = 0; i < parts.length; i++) {
			types[i] = parts[i].getType();
			values[i] = parts[i].getAccessor().invoke(base);
			if (parts[i].getName().equals("modelCustomisation")) {
				values[i] = layers;
			}
		}
		return ClientInformation.class.getDeclaredConstructor(types).newInstance(values);
	}

	private static void spawnOne(MinecraftServer server, Scenario.FakePlayerSpec spec, String name) throws Exception {
		String tag = spec.tag;
		ServerLevel level = server.overworld();
		GameProfile profile = profileOf(name, spec.skin, spec.slim);
		ClientInformation information;
		try {
			information = informationWith(spec.parts != null ? spec.parts : (spec.hat != null && spec.hat ? 127 : 0));
		} catch (ReflectiveOperationException | RuntimeException e) {
			System.out.println("[mako-oracle] fake player options: " + e);
			information = ClientInformation.createDefault();
		}
		Bot player = new Bot(server, level, profile, information);
		if (spec.listName != null) {
			player.listName = parseText(spec.listName);
		}
		if (spec.listOrder != null) {
			player.listOrder = spec.listOrder;
		}
		Connection connection = new QuietConnection();
		for (Field f : Connection.class.getDeclaredFields()) {
			if (Channel.class.isAssignableFrom(f.getType())) {
				f.setAccessible(true);
				f.set(connection, new EmbeddedChannel());
			}
		}
		server.getPlayerList().placeNewPlayer(connection, player,
				new CommonListenerCookie(profile, spec.latency == null ? 0 : spec.latency, player.clientInformation(), false));
		if (tag != null) {
			player.addTag(tag);
		}
		if (spec.latency != null) {
			setLatency(player, spec.latency);
			sendInfo(server, player, "UPDATE_LATENCY", java.util.Map.of("latency", spec.latency));
		}
		markLoaded(player);
		PLAYERS.add(player);
	}

	private static final java.util.List<ServerPlayer> PLAYERS = new java.util.ArrayList<>();

	/** A real client tells the server it finished loading; without that the server treats the player as not there yet. */
	private static void markLoaded(ServerPlayer player) {
		try {
			Class<?> packet = Class.forName("net.minecraft.network.protocol.game.ServerboundPlayerLoadedPacket");
			Object instance;
			try {
				java.lang.reflect.Constructor<?> c = packet.getDeclaredConstructor();
				c.setAccessible(true);
				instance = c.newInstance();
			} catch (NoSuchMethodException e) {
				Field f = packet.getDeclaredField("INSTANCE");
				instance = f.get(null);
			}
			for (java.lang.reflect.Method m : player.connection.getClass().getMethods()) {
				if (m.getParameterCount() == 1 && m.getParameterTypes()[0] == packet) {
					m.invoke(player.connection, instance);
				}
			}
		} catch (ReflectiveOperationException | RuntimeException e) {
			System.out.println("[mako-oracle] fake player loaded flag: " + e);
		}
	}

	/** Swimming flags, which the server keeps while the player sprints in water. */
	static void swim(String name) {
		for (ServerPlayer p : PLAYERS) {
			if (p.getScoreboardName().equals(name)) {
				p.setSprinting(true);
				p.setSwimming(true);
			}
		}
	}

	static void glide(String name) {
		for (ServerPlayer p : PLAYERS) {
			if (p.getScoreboardName().equals(name)) {
				p.startFallFlying();
			}
		}
	}

	/** The server ticks a connected player from its connection; ours has none, so tick it by hand. */
	static void tick(MinecraftServer server) {
		if (server == null || PLAYERS.isEmpty()) {
			return;
		}
		server.execute(() -> {
			for (ServerPlayer p : new java.util.ArrayList<>(PLAYERS)) {
				p.doTick();
			}
		});
	}

	private static Component parseText(String json) {
		try {
			com.google.gson.JsonElement element = com.google.gson.JsonParser.parseString(json);
			Object codec = Class.forName("net.minecraft.network.chat.ComponentSerialization").getField("CODEC").get(null);
			Object result = codec.getClass().getMethod("parse", com.mojang.serialization.DynamicOps.class, Object.class)
					.invoke(codec, com.mojang.serialization.JsonOps.INSTANCE, element);
			Object parsed = ((com.mojang.serialization.DataResult<?>) result).result().orElse(null);
			if (parsed instanceof Component component) {
				return component;
			}
		} catch (ReflectiveOperationException | RuntimeException e) {
			System.out.println("[mako-oracle] fake player list name: " + e);
		}
		return Component.literal(json);
	}

	private static void setLatency(ServerPlayer player, int latency) {
		for (Class<?> c = player.connection.getClass(); c != null; c = c.getSuperclass()) {
			try {
				Field f = c.getDeclaredField("latency");
				f.setAccessible(true);
				f.setInt(player.connection, latency);
				return;
			} catch (ReflectiveOperationException | RuntimeException e) {
				// Look in the parent class.
			}
		}
		System.out.println("[mako-oracle] fake player latency field not found");
	}

	/** Sends the client a Player Info Update for one player with some entry values replaced. */
	private static void sendInfo(MinecraftServer server, ServerPlayer player, String action,
			java.util.Map<String, Object> changes) throws ReflectiveOperationException {
		Class<?> packetClass = Class.forName("net.minecraft.network.protocol.game.ClientboundPlayerInfoUpdatePacket");
		Class<?> entryClass = Class.forName("net.minecraft.network.protocol.game.ClientboundPlayerInfoUpdatePacket$Entry");
		Class<?> actionClass = Class.forName("net.minecraft.network.protocol.game.ClientboundPlayerInfoUpdatePacket$Action");
		java.lang.reflect.Constructor<?> fromPlayer = entryClass.getDeclaredConstructor(ServerPlayer.class);
		fromPlayer.setAccessible(true);
		Object entry = fromPlayer.newInstance(player);
		java.lang.reflect.RecordComponent[] parts = entryClass.getRecordComponents();
		Object[] values = new Object[parts.length];
		Class<?>[] types = new Class<?>[parts.length];
		for (int i = 0; i < parts.length; i++) {
			types[i] = parts[i].getType();
			values[i] = parts[i].getAccessor().invoke(entry);
			if (changes.containsKey(parts[i].getName())) {
				values[i] = changes.get(parts[i].getName());
			}
		}
		java.lang.reflect.Constructor<?> canonical = entryClass.getDeclaredConstructor(types);
		canonical.setAccessible(true);
		Object changed = canonical.newInstance(values);
		@SuppressWarnings({"unchecked", "rawtypes"})
		Object actions = java.util.EnumSet.of((Enum) Enum.valueOf((Class) actionClass, action));
		// The packet has no public constructor for finished entries: build it for the player, then swap the list.
		java.lang.reflect.Constructor<?> build = packetClass.getDeclaredConstructor(java.util.EnumSet.class, java.util.Collection.class);
		build.setAccessible(true);
		Object packet = build.newInstance(actions, java.util.List.of(player));
		boolean swapped = false;
		for (Field f : packetClass.getDeclaredFields()) {
			if (List.class.isAssignableFrom(f.getType()) && !java.lang.reflect.Modifier.isStatic(f.getModifiers())) {
				f.setAccessible(true);
				f.set(packet, new java.util.ArrayList<>(java.util.List.of(changed)));
				swapped = true;
			}
		}
		if (!swapped) {
			throw new NoSuchFieldException("player info packet entry list");
		}
		server.getPlayerList().broadcastAll((net.minecraft.network.protocol.Packet<?>) packet);
	}

	/** Changes a connected fake player: ping, listed flag, hat layer, list name and order, sneaking. */
	static void update(MinecraftServer server, Scenario.FakePlayerSpec spec) throws Exception {
		ServerPlayer found = server.getPlayerList().getPlayerByName(spec.name);
		if (!(found instanceof Bot player)) {
			System.out.println("[mako-oracle] no fake player " + spec.name);
			return;
		}
		if (spec.latency != null) {
			setLatency(player, spec.latency);
			sendInfo(server, player, "UPDATE_LATENCY", java.util.Map.of("latency", spec.latency));
		}
		if (spec.listed != null) {
			sendInfo(server, player, "UPDATE_LISTED", java.util.Map.of("listed", spec.listed));
		}
		if (spec.hat != null) {
			java.util.Map<String, Object> changes = java.util.Map.of("showHat", spec.hat);
			sendInfo(server, player, "UPDATE_HAT", changes);
		}
		if (spec.listName != null) {
			player.listName = "none".equals(spec.listName) ? null : parseText(spec.listName);
			sendInfo(server, player, "UPDATE_DISPLAY_NAME", new java.util.HashMap<>());
		}
		if (spec.listOrder != null) {
			player.listOrder = spec.listOrder;
			sendInfo(server, player, "UPDATE_LIST_ORDER", new java.util.HashMap<>());
		}
		if (spec.sneak != null) {
			player.setShiftKeyDown(spec.sneak);
		}
	}

	static void removeAll(MinecraftServer server) {
		for (ServerPlayer p : new java.util.ArrayList<>(PLAYERS)) {
			PLAYERS.remove(p);
			server.getPlayerList().remove(p);
		}
	}

	static void remove(MinecraftServer server, String name) {
		ServerPlayer player = server.getPlayerList().getPlayerByName(name);
		if (player != null) {
			PLAYERS.remove(player);
			server.getPlayerList().remove(player);
		}
	}
}
