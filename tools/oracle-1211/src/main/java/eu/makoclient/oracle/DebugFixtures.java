package eu.makoclient.oracle;

import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.function.Supplier;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Vec3i;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.common.ClientboundCustomReportDetailsPacket;
import net.minecraft.network.protocol.game.ClientboundDebugBlockValuePacket;
import net.minecraft.network.protocol.game.ClientboundDebugChunkValuePacket;
import net.minecraft.network.protocol.game.ClientboundDebugEntityValuePacket;
import net.minecraft.network.protocol.game.ClientboundDebugEventPacket;
import net.minecraft.network.protocol.game.ClientboundDebugSamplePacket;
import net.minecraft.network.protocol.game.ClientboundGameTestHighlightPosPacket;
import net.minecraft.network.protocol.game.ClientboundProjectilePowerPacket;
import net.minecraft.network.protocol.game.ClientboundTagQueryPacket;
import net.minecraft.network.protocol.game.ClientboundTestInstanceBlockStatus;
import net.minecraft.util.Unit;
import net.minecraft.util.debug.DebugBeeInfo;
import net.minecraft.util.debug.DebugBrainDump;
import net.minecraft.util.debug.DebugBreezeInfo;
import net.minecraft.util.debug.DebugEntityBlockIntersection;
import net.minecraft.util.debug.DebugGameEventInfo;
import net.minecraft.util.debug.DebugGameEventListenerInfo;
import net.minecraft.util.debug.DebugGoalInfo;
import net.minecraft.util.debug.DebugHiveInfo;
import net.minecraft.util.debug.DebugPathInfo;
import net.minecraft.util.debug.DebugPoiInfo;
import net.minecraft.util.debug.DebugStructureInfo;
import net.minecraft.util.debug.DebugSubscription;
import net.minecraft.util.debug.DebugSubscriptions;
import net.minecraft.util.debugchart.RemoteDebugSampleType;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.pathfinder.Node;
import net.minecraft.world.level.pathfinder.Path;
import net.minecraft.world.level.pathfinder.PathType;
import net.minecraft.world.level.pathfinder.Target;
import net.minecraft.world.level.redstone.Orientation;
import net.minecraft.world.phys.Vec3;

/**
 * The game's own encoding (packet body, without the id) of the clientbound packets a normal server
 * never sends. The values are the ones `mako-difftest/tests/debug_packets_1211.rs` expects.
 */
final class DebugFixtures {
	private static final Map<String, Object> OUT = new LinkedHashMap<>();

	private DebugFixtures() {
	}

	static Map<String, Object> all() {
		OUT.clear();
		put("tag_query", () -> {
			CompoundTag tag = new CompoundTag();
			tag.putString("id", "minecraft:pig");
			tag.putInt("Age", -5);
			return new ClientboundTagQueryPacket(5, tag);
		});
		put("tag_query_none", () -> new ClientboundTagQueryPacket(6, null));
		put("test_status_size", () -> new ClientboundTestInstanceBlockStatus(Component.literal("Passed"),
				Optional.of(new Vec3i(5, 6, 300))));
		put("test_status", () -> new ClientboundTestInstanceBlockStatus(Component.literal("Passed"), Optional.empty()));
		put("game_test_highlight", () -> new ClientboundGameTestHighlightPosPacket(pos(1, 2, 3), pos(-1, -2, -3)));
		put("projectile_power", () -> new ClientboundProjectilePowerPacket(12, -0.125));
		put("custom_report_details", () -> {
			Map<String, String> details = new LinkedHashMap<>();
			details.put("Server", "mako test");
			details.put("Map", "");
			return new ClientboundCustomReportDetailsPacket(details);
		});
		put("debug_sample", () -> new ClientboundDebugSamplePacket(new long[] {1, 2, 3, Long.MAX_VALUE},
				RemoteDebugSampleType.TICK_TIME));

		data("1_bee", () -> DebugSubscriptions.BEES, () -> new DebugBeeInfo(Optional.of(pos(1, 2, 3)), Optional.empty(), 200,
				List.of(pos(-5, 64, 9), pos(0, 0, 0))));
		data("2_brain", () -> DebugSubscriptions.BRAINS, () -> new DebugBrainDump("Bob", "minecraft:farmer", 12, 19.5f, 20.0f,
				"2 bread", true, 3, List.of("core", "work"), List.of(), List.of("home"), List.of("a", "b", "c"),
				new LinkedHashSet<>(List.of(pos(4, 5, 6))), new LinkedHashSet<>()));
		data("3_breeze", () -> DebugSubscriptions.BREEZES,
				() -> new DebugBreezeInfo(Optional.of(77), Optional.of(pos(9, 9, 9))));
		data("4_goals", () -> DebugSubscriptions.GOAL_SELECTORS, () -> new DebugGoalInfo(List.of(
				new DebugGoalInfo.DebugGoal(2, true, "LookAtPlayerGoal"),
				new DebugGoalInfo.DebugGoal(7, false, "FloatGoal"))));
		data("5_path", () -> DebugSubscriptions.ENTITY_PATHS, DebugFixtures::path);
		data("6_intersection", () -> DebugSubscriptions.ENTITY_BLOCK_INTERSECTIONS, () -> DebugEntityBlockIntersection.IN_AIR);
		data("7_hive", () -> DebugSubscriptions.BEE_HIVES,
				() -> new DebugHiveInfo(BuiltInRegistries.BLOCK.byId(5), 3, 5, true));
		data("8_poi", () -> DebugSubscriptions.POIS, () -> new DebugPoiInfo(pos(1, 1, 1),
				BuiltInRegistries.POINT_OF_INTEREST_TYPE.wrapAsHolder(BuiltInRegistries.POINT_OF_INTEREST_TYPE.byId(8)), 1));
		data("9_orientation", () -> DebugSubscriptions.REDSTONE_WIRE_ORIENTATIONS, () -> Orientation.fromIndex(11));
		data("10_village", () -> DebugSubscriptions.VILLAGE_SECTIONS, () -> Unit.INSTANCE);
		data("11_raid", () -> DebugSubscriptions.RAIDS, () -> List.of(pos(1, 2, 3), pos(3, 2, 1)));
		data("12_structure", () -> DebugSubscriptions.STRUCTURES, () -> List.of(new DebugStructureInfo(
				new BoundingBox(0, 0, 0, 15, 15, 15), List.of(
						new DebugStructureInfo.Piece(new BoundingBox(0, 0, 0, 7, 7, 7), true),
						new DebugStructureInfo.Piece(new BoundingBox(8, 8, 8, 15, 15, 15), false)))));
		data("13_listener", () -> DebugSubscriptions.GAME_EVENT_LISTENERS, () -> new DebugGameEventListenerInfo(8));
		data("14_neighbor", () -> DebugSubscriptions.NEIGHBOR_UPDATES, () -> pos(-1, -2, -3));
		data("15_game_event", () -> DebugSubscriptions.GAME_EVENTS, () -> new DebugGameEventInfo(
				BuiltInRegistries.GAME_EVENT.wrapAsHolder(BuiltInRegistries.GAME_EVENT.byId(3)), new Vec3(1.5, -2.5, 1e9)));
		put("entity_0_empty", () -> new ClientboundDebugEntityValuePacket(4242,
				DebugSubscriptions.DEDICATED_SERVER_TICK_TIME.emptyUpdate()));
		put("event_0", () -> new ClientboundDebugEventPacket(event(DebugSubscriptions.DEDICATED_SERVER_TICK_TIME)));
		return new LinkedHashMap<>(OUT);
	}

	@SuppressWarnings("unchecked")
	private static <T> DebugSubscription.Event<T> event(DebugSubscription<?> subscription) {
		return ((DebugSubscription<T>) subscription).packEvent(null);
	}

	private static <T> void data(String name, Supplier<DebugSubscription<T>> subscription, Supplier<T> value) {
		put("event_" + name, () -> new ClientboundDebugEventPacket(subscription.get().packEvent(value.get())));
		put("entity_" + name, () -> new ClientboundDebugEntityValuePacket(4242, subscription.get().packUpdate(value.get())));
		put("block_" + name, () -> new ClientboundDebugBlockValuePacket(pos(100, -20, -300),
				subscription.get().packUpdate(value.get())));
		put("chunk_" + name, () -> new ClientboundDebugChunkValuePacket(new ChunkPos(-4, 9),
				subscription.get().packUpdate(value.get())));
		put("entity_" + name + "_empty", () -> new ClientboundDebugEntityValuePacket(4242, subscription.get().emptyUpdate()));
	}

	private static BlockPos pos(int x, int y, int z) {
		return new BlockPos(x, y, z);
	}

	private static Node node(int i) {
		Node node = new Node(i, -i, i * 3);
		node.walkedDistance = 1.5f;
		node.costMalus = -1.0f;
		node.closed = i % 2 == 0;
		node.type = PathType.values()[25];
		node.f = 7.25f;
		return node;
	}

	private static DebugPathInfo path() {
		try {
			Path path = new Path(List.of(node(1), node(2)), pos(10, 70, -10), false);
			path.setNextNodeIndex(4);
			Set<Target> targets = new LinkedHashSet<>();
			targets.add(new Target(node(3)));
			Field field = Path.class.getDeclaredField("debugData");
			field.setAccessible(true);
			field.set(path, new Path.DebugData(new Node[0], new Node[] {node(4)}, targets));
			return new DebugPathInfo(path, 16.0f);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
	}

	private static void put(String name, Supplier<Packet<?>> packet) {
		try {
			OUT.put(name, Capture.wire(packet.get()));
		} catch (ReflectiveOperationException | RuntimeException e) {
			OUT.put(name, "error: " + e);
		}
	}
}
