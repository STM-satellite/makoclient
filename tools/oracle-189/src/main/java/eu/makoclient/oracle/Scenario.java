package eu.makoclient.oracle;

import com.google.gson.annotations.SerializedName;
import java.util.ArrayList;
import java.util.List;

final class Scenario {
	String name;
	Start start;
	int settle = 20;
	boolean creative;
	boolean adventure;
	boolean spectator;
	boolean wire;
	boolean sounds;
	boolean fall;
	@SerializedName("allow_death")
	boolean allowDeath;
	@SerializedName("hit_particles")
	boolean hitParticles;
	boolean projectiles;
	@SerializedName("held_state")
	boolean heldState;
	boolean loose;
	int selected;
	int food = 20;
	/** Time of day in ticks for the scenario; 6000 (noon) when absent. */
	Integer time;
	/** Render distance in chunks for screenshot runs; 8 when absent. */
	@SerializedName("view_distance")
	Integer viewDistance;
	/** Clouds in screenshot runs; true (fancy) when absent. */
	Boolean clouds;
	/** Fancy graphics and smooth lighting (0 off, 1 minimum, 2 maximum) for a screenshot run. */
	Boolean fancy;
	Integer ao;
	/** "clear" (default), "rain" or "thunder". */
	String weather = "clear";
	/** Screenshot runs show ordinary particles instead of the minimal setting. */
	@SerializedName("shot_particles")
	boolean shotParticles;
	/** Screenshot runs keep the HUD and hand instead of pressing F1. */
	@SerializedName("shot_hud")
	boolean shotHud;
	int[][] probe = new int[0][];
	@SerializedName("light_probe")
	int[][] lightProbe = new int[0][];
	List<Stack> hotbar = new ArrayList<>();
	List<Stack> armor = new ArrayList<>();
	List<Stack> inventory = new ArrayList<>();
	List<Effect> effects = new ArrayList<>();
	List<Event> events = new ArrayList<>();
	List<Box> blocks = new ArrayList<>();
	/** Sign blocks with text, placed after the blocks through the server's setblock command. */
	List<SignText> signs = new ArrayList<>();
	List<Step> steps = new ArrayList<>();
	List<Target> entities = new ArrayList<>();
	Mount mount;

	static final class Start {
		double x;
		double y;
		double z;
		float yaw;
		float pitch;
	}

	static final class Stack {
		int slot;
		int item;
		int count = 1;
		int damage;
		int[][] ench = new int[0][];
		String name;
		@SerializedName("can_destroy")
		String[] canDestroy = new String[0];
		@SerializedName("can_place_on")
		String[] canPlaceOn = new String[0];
		boolean silent;
		boolean container;
	}

	static final class SignText {
		int x;
		int y;
		int z;
		/** 63 standing sign or 68 wall sign. */
		int id = 68;
		int meta;
		String[] lines = new String[4];
	}

	static final class Effect {
		int id;
		int amplifier;
		int duration = 1000000;
	}

	static final class Event {
		int tick;
		Stack replace;
		@SerializedName("held_slot")
		Integer heldSlot;
		@SerializedName("client_effect")
		Effect clientEffect;
		Effect effect;
		@SerializedName("raw_effect")
		Effect rawEffect;
		@SerializedName("remove_effect")
		Integer removeEffect;
		Abilities abilities;
		Edge border;
		Attribute attribute;
		String gamemode;
		Boolean mount;
		/** With mount: the server's boat spawns this many blocks above the player instead of just below. */
		@SerializedName("mount_above")
		Double mountAbove;
		Boolean dismount;
		/** The server sends a swing Animation (0) for the player's own entity. */
		@SerializedName("self_swing")
		Boolean selfSwing;
		Ui ui;
		Window open;
		Stack set;
		@SerializedName("server_close")
		boolean serverClose;
		Spawn particle;
		@SerializedName("hit_animation")
		Integer hitAnimation;
		@SerializedName("falling_hit")
		Boolean fallingHit;
		Float damage;
		Blast explosion;
		@SerializedName("self_move")
		SelfMove selfMove;
		@SerializedName("server_respawn")
		Integer serverRespawn;
		@SerializedName("server_flags")
		Integer serverFlags;
		@SerializedName("server_speed")
		ServerSpeed serverSpeed;
		Teleport teleport;
		@SerializedName("server_teleport")
		Teleport serverTeleport;
		@SerializedName("server_sprint")
		Boolean serverSprint;
		/** Blocks the integrated server sets at this tick, for example a water source taken away so the water drains. */
		@SerializedName("set_blocks")
		List<Box> setBlocks;
	}

	static final class ServerSpeed {
		double base = 0.1;
		List<Attribute> modifiers = new ArrayList<>();
	}

	static final class Teleport {
		double x;
		double y;
		double z;
		float yaw;
		float pitch;
		int flags;
		@SerializedName("sync_server")
		boolean syncServer = true;
	}

	static final class SelfMove {
		int[] teleport;
		int[] delta;
		int yaw;
		int pitch;
		@SerializedName("on_ground")
		boolean onGround = true;
	}

	static final class Blast {
		double[] at;
		float radius = 3;
	}

	static final class Edge {
		double[] center;
		Double size;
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
		int operation;
		boolean remove;
	}

	static final class Spawn {
		int id;
		double[] at;
		double[] velocity = new double[3];
		int[] data = new int[0];
		int repeat = 1;
	}

	static final class Window {
		String kind = "chest";
		int rows = 3;
		String title = "Container";
		List<Stack> items = new ArrayList<>();
	}

	static final class Ui {
		String open;
		String close;
		String mouse;
		Integer slot;
		int button;
		boolean shift;
		boolean ctrl;
		Integer key;
		String ch;
		Integer hover;
		int[] at;
		Float scroll;
	}

	static final class Box {
		int[] from;
		int[] to;
		int id;
		int meta;
	}

	static final class Mount {
		String type = "object";
		int id;
		String name;
		double x;
		double y;
		double z;
		float yaw;
		boolean saddled;
	}

	static final class Target {
		String type = "player";
		int id;
		String name;
		double x;
		double y;
		double z;
		int facing = -1;
		String motive;
		boolean elder;
		boolean saddled;
		int[] block;
	}

	static final class Step {
		int ticks;
		String keys = "";
		Float yaw;
		Float pitch;
		double[] velocity;
		Integer slot;
		/** Saves the real client's frame as screenshots/{scenario}-{name}.png on the last tick of this step. */
		String screenshot;
	}

	void validate(String file) {
		for (Step step : steps) {
			if (step.screenshot != null && !step.screenshot.matches("[a-z0-9_-]+")) {
				throw new IllegalStateException(file + ": screenshot names use a-z, 0-9, _ and -");
			}
		}
		if (!weather.equals("clear") && !weather.equals("rain") && !weather.equals("thunder")) {
			throw new IllegalStateException(file + ": weather is clear, rain or thunder");
		}
		if (name == null || start == null || steps.isEmpty()) {
			throw new IllegalStateException(file + ": name, start and steps are required");
		}
		for (Box box : blocks) {
			if (box.from == null || box.to == null || box.from.length != 3 || box.to.length != 3) {
				throw new IllegalStateException(file + ": block boxes need from and to [x, y, z]");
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
			if (stack.slot < 1 || stack.slot > 44) {
				throw new IllegalStateException(file + ": inventory slot needs 1..44");
			}
		}
		for (Event event : events) {
			if (event.setBlocks != null) {
				for (Box box : event.setBlocks) {
					if (box.from == null || box.to == null || box.from.length != 3 || box.to.length != 3) {
						throw new IllegalStateException(file + ": set_blocks boxes need from and to [x, y, z]");
					}
				}
			}
			if (event.tick < 0 || event.tick >= totalTicks()) {
				throw new IllegalStateException(file + ": event tick is outside the scenario");
			}
			if (event.replace != null && (event.replace.slot < 0 || event.replace.slot > 8)) {
				throw new IllegalStateException(file + ": event slot needs 0..8");
			}
			if (event.particle != null && (event.particle.at == null || event.particle.at.length != 3
					|| event.particle.velocity.length != 3 || event.particle.repeat < 1)) {
				throw new IllegalStateException(file + ": particle needs at [x, y, z], velocity [x, y, z] and repeat >= 1");
			}
			if (event.heldSlot != null && (event.heldSlot < -1 || event.heldSlot > 8)) {
				throw new IllegalStateException(file + ": event held slot needs -1..8");
			}
			if (event.explosion != null && (event.explosion.at == null || event.explosion.at.length != 3)) {
				throw new IllegalStateException(file + ": explosion needs at [x, y, z]");
			}
		}
		for (Target target : entities) {
			boolean known = "player".equals(target.type) || "pig".equals(target.type)
					|| "mob".equals(target.type) || ("object".equals(target.type) && target.name != null);
			if (!known) {
				throw new IllegalStateException(file + ": entity type must be player, pig, mob (with id) or object (with name)");
			}
		}
		for (Step step : steps) {
			if (step.ticks <= 0 || !step.keys.matches("[WASDJNRLCUVM]*")) {
				throw new IllegalStateException(file + ": steps need ticks > 0 and keys from WASDJNRLCUVM");
			}
			if (step.slot != null && (step.slot < 0 || step.slot > 8)) {
				throw new IllegalStateException(file + ": step slot needs 0..8");
			}
			if (step.velocity != null && step.velocity.length != 3) {
				throw new IllegalStateException(file + ": velocity needs [x, y, z]");
			}
		}
	}

	boolean combat() {
		if (!entities.isEmpty()) {
			return true;
		}
		for (Step step : steps) {
			if (step.keys.matches(".*[LCUV].*")) {
				return true;
			}
		}
		return false;
	}

	boolean windows() {
		if (!inventory.isEmpty()) {
			return true;
		}
		for (Event event : events) {
			if (event.ui != null || event.open != null || event.set != null || event.serverClose) {
				return true;
			}
		}
		return false;
	}

	boolean particles() {
		for (Event event : events) {
			if (event.particle != null) {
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

	String keysAt(int tick) {
		int remaining = tick;
		for (Step step : steps) {
			if (remaining < step.ticks) {
				return step.keys;
			}
			remaining -= step.ticks;
		}
		throw new IllegalStateException("tick " + tick + " is past the end of " + name);
	}
}
