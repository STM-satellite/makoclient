package eu.makoclient.oracle;

import com.google.gson.annotations.SerializedName;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

final class Scenario {
	String name;
	/** Dimension id the scenario runs in (minecraft:the_nether); the overworld when absent. */
	String dimension;
	Start start;
	int settle = 20;
	boolean creative;
	boolean adventure;
	boolean spectator;
	boolean wire;
	/** Ask the real client what every entity does with every item (EntityUseProbe). */
	/** Asks the client what a right click does on every block with every item (BlockUseProbe). */
	@SerializedName("block_use_probe")
	boolean blockUseProbe;
	@SerializedName("entity_use_probe")
	boolean entityUseProbe;
	/** Records the tooltip lines of every stack in the open menu at the last tick. */
	boolean tooltips;
	/** Records, for each slot of the first open container menu, which items it accepts. */
	@com.google.gson.annotations.SerializedName("slot_rules")
	boolean slotRules;
	/**
	 * Client options set for this scenario and put back when it ends, by their name in the options object
	 * (chatScale, chatOpacity, textBackgroundOpacity, chatLineSpacing, chatWidth, chatHeightFocused, chatDelay, ...).
	 * Sliders take the number; whole-number and on/off options take it rounded or as 0 and 1.
	 */
	Map<String, Double> options = new LinkedHashMap<>();
	/** The window's width and height in a screenshot run, 854x480 without it (large GUI scales need more). */
	int[] window;
	/** Skin parts switched off for this scenario, by their options name (hat, jacket, left_sleeve, ...). */
	@SerializedName("hide_parts")
	List<String> hideParts = new ArrayList<>();
	/** Key bindings changed for this scenario, by binding name (key.drop) to input name (key.mouse.4). */
	Map<String, String> binds = new LinkedHashMap<>();
	/** A language code (cs_cz) the client switches to for this scenario and back from. */
	String language;
	boolean particles;
	boolean fall;
	boolean loose;
	boolean elytra;
	boolean hurt;
	/** Records the first-person hand heights, the swaying angles and the drawn items each tick. */
	boolean hand;
	/** Writes every packet the client received and sent since the last scenario, with its payload. */
	@SerializedName("received_wire")
	boolean receivedWire;
	/** Keeps the toasts the real client shows (the shot runs clear them every tick otherwise). */
	boolean toasts;

	/** Keeps the View Bobbing option on for the shot runs (they switch it off otherwise). */
	@SerializedName("bob_view")
	boolean bobView;
	/** Takes each shot right after the next rendered frame and writes that frame's partial tick and camera. */
	@SerializedName("shot_after_frame")
	boolean shotAfterFrame;
	/** Writes `block-sounds.json` and `sound-events.json` next to this trace. */
	@SerializedName("dump_light_table")
	boolean dumpLightTable;
	/**
	 * Boxes (x0, y0, z0, x1, y1, z1) whose client sky light, block light and block states every
	 * screenshot's state records; the chunk packets around them go into the trace as light_wire.
	 */
	@SerializedName("light_boxes")
	int[][] lightBoxes = new int[0][];
	@SerializedName("dump_block_sounds")
	boolean dumpBlockSounds;
	/** Writes `sounds-catalog.json`: the game's sounds.json reduced to attenuation distances and music events. */
	@SerializedName("dump_sound_devices")
	boolean dumpSoundDevices;
	@SerializedName("dump_sound_catalog")
	boolean dumpSoundCatalog;
	/** Writes `particle-types.json`: the particle type registry with network ids. */
	@SerializedName("dump_particle_types")
	boolean dumpParticleTypes;
	/** Writes `data-serializer-users.json`: which serializer ids the entity classes declare. */
	@SerializedName("dump_data_serializers")
	boolean dumpDataSerializers;
	/** Records the music manager's fields (timers, current track) each tick. */
	boolean music;
	/** The master volume for this scenario; the run is silent otherwise. */
	@SerializedName("master_volume")
	Double masterVolume;
	/** Writes `eye-heights.json`: eye height and height of every entity type. */
	@SerializedName("dump_eyes")
	boolean dumpEyes;
	/** Writes `registry-biomes.json`: every biome and dimension type as the client holds them, in network form. */
	@SerializedName("dump_biomes")
	boolean dumpBiomes;
	/** Writes `net-fixtures.json`: vanilla's encoding of packets the integrated server never sends. */
	@SerializedName("net_fixtures")
	boolean netFixtures;

	/** Writes `debug-fixtures.json`: vanilla's encoding of the debug, game test and report packets. */
	@SerializedName("debug_fixtures")
	boolean debugFixtures;
	boolean riptide;
	/** Records the gliding and spin attack flags and the nearby rockets each tick. */
	boolean flight;
	boolean swim;
	/** Records pose, box height, eye height and swim amount of every other living entity near the player each tick. */
	@SerializedName("swim_amounts")
	boolean swimAmounts;
	/** Records the client's own position, previous position, rotations and head and body yaw of every other entity near the player each tick, and the move, teleport and head packets it handles. */
	@SerializedName("remote_motion")
	boolean remoteMotion;
	/**
	 * Records, each tick, what the client holds for every other entity near the player after it handled
	 * the server's packets: its entity data entries (index, type, wire bytes, whether still the default),
	 * the flags, name, pose, health, baby and held and worn items through the entity's public getters,
	 * the swing and hurt fields of living entities, and the entity packets handled that tick (wire bytes).
	 */
	@SerializedName("entity_state")
	boolean entityState;
	/** Records the field of view modifier each tick. */
	@SerializedName("fov_trace")
	boolean fovTrace;
	/** The FOV Effects option, 1 unless the scenario says otherwise. */
	@SerializedName("fov_effects")
	Double fovEffects;
	/** The Glint Speed option, 0.5 unless the scenario says otherwise. */
	@SerializedName("glint_speed")
	Double glintSpeed;
	/**
	 * Block positions of chests and shulker boxes: each tick the client's lid openness there is recorded
	 * (`lids`: position, class, and the lid controller's value at partial tick 0 and 1 as float bits).
	 */
	@SerializedName("probe_lids")
	List<int[]> probeLids = new ArrayList<>();
	/**
	 * Records, each tick, the client's player list as the tab list shows it: the entries in display order with
	 * game mode, ping, listed flag, hat, list order, display name, the name drawn (team decorated) and the
	 * skin the client picked, plus every entry by id.
	 */
	@SerializedName("tab_state")
	boolean tabState;
	/** Records the camera's eased eye height and its value one tick earlier each tick. */
	/** Records each tick the flying and walking speed, the abilities, the camera entity and the open screen. */
	@SerializedName("spectator_state")
	boolean spectatorState;
	@SerializedName("camera_eye")
	boolean cameraEye;
	/** Records where the camera is (position, angles, whether it is detached from the eye) each tick. */
	@SerializedName("camera_pos")
	boolean cameraPos;
	/** Record the physics attributes (gravity, jump, step height, scale ...) every tick. */
	@SerializedName("attrs")
	boolean attrs;
	/** A current moves the player during setup, so the start position is not waited for. */
	@SerializedName("free_start")
	boolean freeStart;
	boolean combat;
	/** Lists every other serverbound packet by class name too. */
	@SerializedName("all_packets")
	boolean allPackets;
	/** Writes the frame each tick ran in, its time and the partial tick the frame left over. */
	@SerializedName("frame_times")
	boolean frameTimes;
	/** Writes the position and motion of every scenario entity each tick. */
	@SerializedName("record_targets")
	boolean recordTargets;
	/** Writes the arrows and tridents in the client world (position, motion, synced data) each tick. */
	boolean projectiles;
	/** Writes every particle of the client's particle engine each tick: class, sprite and all numeric fields. */
	/**
	 * Positions whose client light (sky, block) every screenshot's state records; the chunk and light update
	 * packets of the first position's column go into the trace as light_wire.
	 */
	@SerializedName("light_probe")
	int[][] lightProbe = new int[0][];
	@SerializedName("record_particles")
	boolean recordParticles;
	/** Writes the model pose of every living entity drawn since the last tick. */
	@SerializedName("record_model")
	boolean recordModel;
	/** Writes the first-person item matrix of every frame drawn since the last tick. */
	@SerializedName("record_hand")
	boolean recordHand;
	@SerializedName("held_state")
	boolean heldState;
	/** The rotation is set only by steps that give one, so the game's own turns stay. */
	@SerializedName("free_look")
	boolean freeLook;
	int selected;
	int food = 20;
	int[][] probe = new int[0][];
	List<Stack> hotbar = new ArrayList<>();
	/** Maps the server creates before the scenario: known colours under a fixed map id. */
	List<MapSpec> maps = new ArrayList<>();
	List<Stack> armor = new ArrayList<>();
	List<Stack> inventory = new ArrayList<>();
	Stack offhand;
	List<Effect> effects = new ArrayList<>();
	/** Transient attribute modifiers added to the player during setup (digging speed attributes, for example). */
	List<Attribute> attributes = new ArrayList<>();
	List<Event> events = new ArrayList<>();
	List<Box> blocks = new ArrayList<>();
	List<Step> steps = new ArrayList<>();
	List<Target> entities = new ArrayList<>();
	Mount mount;
	/** Server commands run when the scenario ends, to remove boss bars, scoreboards and the like. */
	List<String> cleanup = new ArrayList<>();
	/** Resource paths inside the game jar (recipes, tags) written into the trace as text, for server-side replays. */
	@SerializedName("dump_resources")
	List<String> dumpResources = new ArrayList<>();

	static final class Start {
		double x;
		double y;
		double z;
		float yaw;
		float pitch;
	}

	static final class MapSpec {
		int id;
		/** "palette": every colour code 0..247 in 8 x 8 pixel cells, left to right, top to bottom. */
		String pattern = "palette";
		int scale;
		int x;
		int z;
		boolean tracking;
		/** Leave the map unlocked (its tooltip shows the scaling line). */
		boolean unlocked;
		List<DecorationSpec> decorations = new ArrayList<>();
	}

	/** A map marker: a decoration type name (red_x, banner_white, ...), a world position and a turn in degrees. */
	static final class DecorationSpec {
		String type;
		double x;
		double z;
		double rotation;
	}

	static final class Stack {
		/** A filled map's id (a map from "maps"). */
		@SerializedName("map_id")
		Integer mapId;
		int slot;
		String item;
		int count = 1;
		/** With "set": true edits the open menu instead of the player menu. */
		boolean container;
		Ench[] ench = new Ench[0];
		String name;
		Integer damage;
		@SerializedName("custom_name")
		String customName;
		boolean unbreakable;
		/** A potion's type (minecraft:swiftness). */
		String potion;
		/** A bundle's contents. */
		List<Stack> bundle;
	}

	static final class Cooldown {
		String item;
		int ticks;
	}

	static final class Ench {
		String id;
		int level = 1;
	}

	static final class Effect {
		String effect;
		int amplifier;
		int duration = 1000000;
	}

	/** A level event (World Event packet) the integrated server sends to everyone near `pos`. */
	static final class LevelEventSpec {
		int type;
		int[] pos;
		int data;
		boolean global;
	}

	/** Particles the integrated server sends (the Level Particles packet), with both of its flags. */
	static final class ParticleSpec {
		String type;
		double[] pos;
		double[] spread = new double[3];
		double speed;
		int count = 1;
		boolean force;
		boolean always;
	}

	/** An Entity Event packet for every entity carrying `tag`, or for the player without one. */
	static final class EntityEventSpec {
		String tag;
		int status;
	}

	static final class Event {
		/** The integrated server puts the item's cooldown group on cooldown. */
		Cooldown cooldown;
		int tick;
		/** Holds the client thread this long, as a slow frame would. */
		@SerializedName("stall_ms")
		int stallMs;
		@SerializedName("send_particles")
		ParticleSpec sendParticles;
		@SerializedName("entity_event")
		EntityEventSpec entityEvent;
		@SerializedName("level_event")
		LevelEventSpec levelEvent;
		@SerializedName("held_slot")
		Integer heldSlot;
		Effect effect;
		@SerializedName("remove_effect")
		String removeEffect;
		Abilities abilities;
		Attribute attribute;
		String gamemode;
		double[] velocity;
		Boolean mount;
		/** The integrated server spawns this entity and seats the player on it. */
		@SerializedName("server_mount")
		Mount serverMount;
		/** The integrated server takes the player off its vehicle. */
		@SerializedName("server_dismount")
		Boolean serverDismount;
		/** The integrated server spawns this vehicle without seating anyone, to be ridden later by server_ride. */
		@SerializedName("server_vehicle")
		Mount serverVehicle;
		/** The integrated server seats the player on the vehicle from server_vehicle. */
		@SerializedName("server_ride")
		Boolean serverRide;
		/** The integrated server sends the rider a Move Vehicle with this place. */
		@SerializedName("server_vehicle_move")
		Position serverVehicleMove;
		/** The integrated server sends the player a position without getting them off. */
		@SerializedName("server_position")
		Position serverPosition;
		@SerializedName("server_motion")
		double[] serverMotion;
		@SerializedName("server_mob")
		Target serverMob;
		@SerializedName("server_mob_attack")
		Boolean serverMobAttack;
		/** The integrated server replaces this block, normally to break it without client input. */
		@SerializedName("server_block")
		ServerBlock serverBlock;
		/** The integrated server makes entities swing an arm: the client then handles an Animate packet. */
		@SerializedName("server_swing")
		Swing serverSwing;
		/**
		 * The integrated server queues a block event (what a chest sends when a player opens it) without anyone
		 * opening a screen: the client gets a Block Event packet and moves the lid.
		 */
		@SerializedName("server_block_event")
		BlockEventSpec serverBlockEvent;
		/** The integrated server adds (or removes) a second connected player. */
		@SerializedName("server_fake_player")
		FakePlayerSpec serverFakePlayer;
		/** The integrated server starts the glide of the fake player of this name. */
		@SerializedName("server_swim")
		String serverSwim;
		@SerializedName("server_glide")
		String serverGlide;
		@SerializedName("server_tab_list")
		TabText serverTabList;
		/** Vanilla commands run on the integrated server at this tick, such as "effect give @p minecraft:poison 1000". */
		List<String> commands = new ArrayList<>();
		/** A real screen action: open the inventory, press, drag or release a mouse button on a slot, press a key. */
		Ui ui;
		/** The integrated server opens a container menu for the player. */
		Window open;
		/** The integrated server sets a slot of the open menu (or of the player menu without "container"). */
		Stack set;
		@SerializedName("server_close")
		boolean serverClose;
		/** A command the integrated server runs with full permission, for example a give with components. */
		String command;
		/** The player right-clicks the nearest villager, which opens its trading screen. */
		Boolean trade;
		/** Waypoint packet bodies (hex) the client handles as if the server had sent them. */
		@SerializedName("client_waypoint")
		List<String> clientWaypoint = new ArrayList<>();
		/** Set Experience packet bodies (hex), handled the same way. */
		@SerializedName("client_experience")
		List<String> clientExperience = new ArrayList<>();
		/** The player presses Respawn on the death screen (the real Perform Respawn client command). */
		boolean respawn;
		/** The integrated server awards the player statistics, as mining, crafting or killing would. */
		@SerializedName("award_stats")
		List<StatAward> awardStats;
	}

	/** kind: mined, crafted, used, broken, picked_up, dropped (items and blocks), killed, killed_by (entity types). */
	static final class StatAward {
		String kind;
		String id;
		int count = 1;
	}

	static final class BlockEventSpec {
		int[] pos;
		/** The block's name, for our replay harness (the real server reads the block at the position). */
		String block;
		/** Event id: 1 is "viewer count" for chests and the open or close flag for shulker boxes. */
		int type = 1;
		int param = 1;
	}

	static final class FakePlayerSpec {
		String name = "Bot";
		String tag;
		boolean remove;
		/** Remove every fake player. */
		boolean all;
		/** Change the connected player of this name instead of adding one. */
		boolean update;
		/** Add this many players, named `name` plus a two digit number. */
		int count;
		Integer latency;
		Boolean listed;
		Boolean hat;
		/** The skin parts byte at spawn (1 cape, 2 jacket, ...; 127 all), overriding `hat`. */
		Integer parts;
		/** Tab list display name as JSON text, or `none`. */
		@SerializedName("list_name")
		String listName;
		@SerializedName("list_order")
		Integer listOrder;
		Boolean sneak;
		/** Skin texture hash from textures.minecraft.net (otherwise the default skin of the id). */
		String skin;
		boolean slim;
	}

	/** The integrated server sets the tab list header and footer (no vanilla command does). */
	static final class TabText {
		String header = "";
		String footer = "";
	}

	static final class Swing {
		/** Entities carrying this tag swing (all living entities when absent). */
		String tag;
		/** `main` or `off`. */
		String hand = "main";
		/** The recorded player swings, not the tagged entities. */
		boolean self;
		/** With `self`: send the animation packet alone, past the server's "already swinging" check. */
		boolean raw;
	}

	static final class Window {
		String kind = "chest";
		int rows = 3;
		String title = "Container";
		List<Stack> items = new ArrayList<>();
		/** Synced menu numbers in packet property order: furnace (lit, lit total, cook, cook total), brewing (time, fuel), anvil (cost), enchanting (3 costs, seed, 3 clues, 3 levels). */
		List<Integer> data = new ArrayList<>();
		/** Puts a copy of the player's main hand item into slot 0 (for a book with components). */
		@SerializedName("held_item")
		boolean heldItem;
		/** Puts a copy of the player's main hand item into this slot (a result with components made by a command). */
		@SerializedName("held_slot")
		Integer heldSlot;
		/** The block the menu belongs to (a crafting table must stand there): without it the menu has no world access and crafts nothing. */
		int[] pos;
	}

	/** A saved world written into `saves` before the world list opens. */
	static final class WorldFixture {
		String folder;
		String name;
		long played;
		int mode;
		boolean hardcore;
		boolean cheats;
	}

	static final class Ui {
		String open;
		/** New window size in pixels, as a player dragging the window's corner. */
		int[] window;
		List<WorldFixture> worlds;
		String close;
		String mouse;
		Integer slot;
		int button;
		boolean shift;
		boolean ctrl;
		/** The second click of a double click. */
		@SerializedName("double")
		boolean doubleClick;
		/** GLFW key code. */
		Integer key;
		/** Menu slot under the mouse when the key is pressed (-1 for none). */
		Integer hover;
		/** x is relative to the middle of the window and y to its top, for screens without a panel (books). */
		boolean centered;
		/** Raw mouse position relative to the screen's top left corner (instead of a slot). */
		Double x;
		Double y;
		/** Vertical scroll amount sent to the screen with the mouse at x, y. */
		Double scroll;
		/** Characters typed into the open screen one by one (the real charTyped path), for sign and book editors. */
		String text;
		/** GLFW key codes pressed, in order, through the real keyboard handler; they stay down. */
		List<Integer> press = new ArrayList<>();
		/** GLFW key codes let go of through the real keyboard handler, after the presses. */
		List<Integer> lift = new ArrayList<>();
		/** X key names ("Shift_L") really held down on the display, for what the game asks the keyboard about. */
		@SerializedName("hold_keys")
		List<String> holdKeys = new ArrayList<>();
		/** X key names from hold_keys let go of. */
		@SerializedName("release_keys")
		List<String> releaseKeys = new ArrayList<>();
		/** Wheel notches through the real mouse handler, positive is away from the user. */
		Double wheel;
		/** Sideways wheel notches through the real mouse handler. */
		@SerializedName("wheel_x")
		Double wheelX;
		/** GLFW mouse buttons pressed through the real mouse handler; they stay down. */
		@SerializedName("buttons_press")
		List<Integer> buttonsPress = new ArrayList<>();
		/** GLFW mouse buttons let go of through the real mouse handler, after the presses. */
		@SerializedName("buttons_lift")
		List<Integer> buttonsLift = new ArrayList<>();
	}

	static final class ServerBlock {
		int[] pos;
		String state = "minecraft:air";
		/** Changes only the server's block (no update flag), so the client keeps showing the old state until the server corrects it. */
		boolean silent;
	}

	static final class Abilities {
		Boolean allow;
		Boolean flying;
		@SerializedName("fly_speed")
		Float flySpeed;
		@SerializedName("walk_speed")
		Float walkSpeed;
		Boolean invulnerable;
	}

	static final class Attribute {
		String name;
		String uuid;
		double amount;
		String operation = "add_value";
		boolean remove;
	}

	static final class Box {
		int[] from;
		int[] to;
		String state;
	}

	static final class Mount {
		String type = "object";
		String name;
		double x;
		double y;
		double z;
		float yaw;
		boolean saddled;
		/** Horses only: tamed, so a saddled horse takes the rider's keys. */
		boolean tamed;
		boolean harnessed;
		/** Entity type seated on the vehicle before anyone else, so the player gets the next seat. */
		String passenger;
		/** Base value of the movement speed attribute, when it should not be the default. */
		Double speed;
		/** Base value of the jump strength attribute, when it should not be the default. */
		Double jump;
	}

	static final class Position {
		double x;
		double y;
		double z;
		float yaw;
		float pitch;
	}

	static final class Target {
		String type = "player";
		String name;
		double x;
		double y;
		double z;
		int facing = -1;
		boolean saddled;
		boolean tamed;
		/** Wolves, cats and parrots: tamed through their own setTame(boolean, boolean). */
		boolean owned;
		boolean harnessed;
		Boolean baby;
		Double scale;
		boolean floating;
		String block;
		String item;
		/** Entity type carried as this target's passenger. */
		String passenger;
		/** End crystals: the base plate, on when absent. */
		@SerializedName("show_bottom")
		Boolean showBottom;
		/** End crystals: the block the beam reaches to. */
		@SerializedName("beam_target")
		int[] beamTarget;
	}

	static final class Step {
		int ticks;
		String keys = "";
		Float yaw;
		Float pitch;
		double[] velocity;
		Integer slot;
		/** Presses these hotbar keys (1 to 9) on the first tick of this step, in order. */
		int[] hotbar_keys;
		/** Presses the drop (Q) or swap hands (F) key on the first tick of this step. */
		boolean drop_key;
		boolean swap_key;
		Integer input;
		/**
		 * Saves the real client's frame as screenshots/{scenario}-{name}.png on the last tick of this
		 * step, so the step's length is how long the state has to settle.
		 */
		String screenshot;
		/** Presses the perspective key (F5) this many times on the first tick of this step. */
		int f5;
		/** Presses F1 (hide the HUD) on the first tick of this step. */
		boolean f1;
		/** Holds the player list key (Tab) during this step. */
		boolean tab;
		/** Holds the chat screen open during this step. */
		boolean chat;
		/** Moves the mouse by [yaw, pitch] degrees on the first tick of this step. */
		double[] turn;
		@SerializedName("screenshot_key")
		boolean screenshotKey;
		double[] scroll;
		/** Moves the mouse this far [dx, dy] (window pixels) on the first tick, through the real cursor callback. */
		double[] mouse;
	}

	void validate(String file) {
		if (name == null || start == null || steps.isEmpty()) {
			throw new IllegalStateException(file + ": name, start and steps are required");
		}
		for (Box box : blocks) {
			if (box.from == null || box.to == null || box.from.length != 3 || box.to.length != 3) {
				throw new IllegalStateException(file + ": block boxes need from and to [x, y, z]");
			}
			if (box.state == null || box.state.isEmpty()) {
				throw new IllegalStateException(file + ": block boxes need a state like minecraft:stone[waterlogged=true]");
			}
		}
		if (selected < 0 || selected > 8) {
			throw new IllegalStateException(file + ": selected needs 0..8");
		}
		for (Stack stack : hotbar) {
			if (stack.slot < 0 || stack.slot > 8) {
				throw new IllegalStateException(file + ": hotbar slot needs 0..8");
			}
		}
		for (Stack stack : armor) {
			if (stack.slot < 0 || stack.slot > 3) {
				throw new IllegalStateException(file + ": armor slot needs 0..3");
			}
		}
		for (Stack stack : inventory) {
			if (stack.slot < 0 || stack.slot > 26) {
				throw new IllegalStateException(file + ": inventory slot needs 0..26");
			}
		}
		if (mount != null && (mount.name == null || mount.name.isEmpty())) {
			throw new IllegalStateException(file + ": mount needs an entity type name like minecraft:oak_boat");
		}
		for (Stack stack : allStacks()) {
			if (stack.item == null || stack.item.isEmpty()) {
				throw new IllegalStateException(file + ": stacks need an item name like minecraft:stone");
			}
			if (stack.count <= 0 || stack.count > 64) {
				throw new IllegalStateException(file + ": stack count needs 1..64");
			}
		}
		for (Effect effect : effects) {
			if (effect.effect == null || effect.effect.isEmpty()) {
				throw new IllegalStateException(file + ": effects need a name like minecraft:speed");
			}
		}
		for (Event event : events) {
			if (event.tick < 0 || event.tick >= totalTicks()) {
				throw new IllegalStateException(file + ": event tick is outside the scenario");
			}
			if (event.heldSlot != null && (event.heldSlot < 0 || event.heldSlot > 8)) {
				throw new IllegalStateException(file + ": event held slot needs 0..8");
			}
			if (event.velocity != null && event.velocity.length != 3) {
				throw new IllegalStateException(file + ": event velocity needs [x, y, z]");
			}
			if (event.serverMotion != null && event.serverMotion.length != 3) {
				throw new IllegalStateException(file + ": event server_motion needs [x, y, z]");
			}
			if (event.serverMount != null && (event.serverMount.name == null || event.serverMount.name.isEmpty())) {
				throw new IllegalStateException(file + ": event server_mount needs an entity type name");
			}
			if (event.serverVehicle != null && (event.serverVehicle.name == null || event.serverVehicle.name.isEmpty())) {
				throw new IllegalStateException(file + ": event server_vehicle needs an entity type name");
			}
			if (event.serverMob != null && (event.serverMob.name == null || event.serverMob.name.isEmpty())) {
				throw new IllegalStateException(file + ": event server_mob needs an entity type name");
			}
			if (event.serverBlock != null && (event.serverBlock.pos == null || event.serverBlock.pos.length != 3
					|| event.serverBlock.state == null || event.serverBlock.state.isEmpty())) {
				throw new IllegalStateException(file + ": event server_block needs pos [x, y, z] and a state");
			}
		}
		for (Target target : entities) {
			boolean known = "player".equals(target.type) || "mob".equals(target.type) && target.name != null
					|| "object".equals(target.type) && target.name != null;
			if (!known) {
				throw new IllegalStateException(file + ": entity type must be player, mob (with name) or object (with name)");
			}
			if (target.facing < -1 || target.facing > 5) {
				throw new IllegalStateException(file + ": entity facing needs -1 or the direction ids 0..5");
			}
			if (target.scale != null && (!Double.isFinite(target.scale) || target.scale <= 0.0)) {
				throw new IllegalStateException(file + ": entity scale needs a positive value");
			}
			if (target.baby != null && !"mob".equals(target.type)
					&& !("object".equals(target.type) && "minecraft:armor_stand".equals(target.name))) {
				throw new IllegalStateException(file + ": only mob entities and armor stands can be baby");
			}
			if (target.scale != null && "player".equals(target.type)) {
				throw new IllegalStateException(file + ": player entity scale is not controlled");
			}
		}
		for (Step step : steps) {
			if (step.ticks <= 0 || !step.keys.matches("[WASDJNRLCUVM]*")) {
				throw new IllegalStateException(file + ": steps need ticks > 0 and keys from WASDJNRLCUVM");
			}
			if (step.input != null && (step.input < 0 || step.input > 127)) {
				throw new IllegalStateException(file + ": step input bitmask needs 0..127");
			}
			if (step.screenshot != null && !step.screenshot.matches("[a-z0-9_-]+")) {
				throw new IllegalStateException(file + ": screenshot names use a-z, 0-9, _ and -");
			}
			if (step.slot != null && (step.slot < 0 || step.slot > 8)) {
				throw new IllegalStateException(file + ": step slot needs 0..8");
			}
			if (step.velocity != null && step.velocity.length != 3) {
				throw new IllegalStateException(file + ": velocity needs [x, y, z]");
			}
		}
	}

	private List<Stack> allStacks() {
		List<Stack> all = new ArrayList<>();
		all.addAll(hotbar);
		all.addAll(armor);
		all.addAll(inventory);
		if (offhand != null) {
			all.add(offhand);
		}
		return all;
	}

	boolean hasUi() {
		for (Event event : events) {
			if (event.ui != null || event.open != null || event.set != null || event.serverClose || event.command != null || event.trade != null) {
				return true;
			}
		}
		return false;
	}

	boolean usesItems() {
		if (heldState) {
			return true;
		}
		for (Step step : steps) {
			if (step.keys.matches(".*[UV].*")) {
				return true;
			}
		}
		return false;
	}

	/** The screenshot name asked for on this tick, which is the last tick of its step, or null. */
	String screenshotAt(int tick) {
		int remaining = tick;
		for (Step step : steps) {
			if (remaining < step.ticks) {
				return remaining == step.ticks - 1 ? step.screenshot : null;
			}
			remaining -= step.ticks;
		}
		return null;
	}

	boolean hasScreenshots() {
		for (Step step : steps) {
			if (step.screenshot != null) {
				return true;
			}
		}
		return false;
	}

	int totalTicks() {
		int total = 0;
		for (Step step : steps) {
			total += step.ticks;
		}
		return total;
	}

	Input inputAt(int tick) {
		int remaining = tick;
		for (Step step : steps) {
			if (remaining < step.ticks) {
				return new Input(step, remaining == 0);
			}
			remaining -= step.ticks;
		}
		throw new IllegalStateException("tick " + tick + " is past the end of " + name);
	}
}
