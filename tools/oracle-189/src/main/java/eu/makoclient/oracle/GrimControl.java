package eu.makoclient.oracle;

import java.io.BufferedWriter;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.option.GameOptions;
import net.minecraft.client.option.KeyBinding;
import net.minecraft.entity.Entity;
import net.minecraft.entity.attribute.EntityAttributes;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.network.packet.c2s.play.ChatMessageC2SPacket;
import net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket;

public final class GrimControl {
	private static final String ROUTE = System.getProperty("mako.grim.route");
	private static final String OUT = System.getProperty("mako.grim.out");
	private static final int START_DELAY = Integer.getInteger("mako.grim.delay", 100);
	private static final int NEVER = 1_000_000;
	private static final double AIM_HEIGHT = 1.3;
	private static final double EYE_HEIGHT = 1.62;

	private static final class Frame {
		boolean forward;
		boolean back;
		boolean left;
		boolean right;
		boolean jump;
		boolean sneak;
		boolean sprint;
		boolean leftHold;
		boolean rightHold;
		boolean leftClick;
		boolean rightClick;
		boolean aim;
		Float yaw;
		Float pitch;
		float turn;
		Integer slot;
		String chat;
	}

	private static List<Frame> frames;
	private static BufferedWriter log;
	private static Thread mainThread;
	private static boolean velocityPending;
	private static int attacks;
	private static int next;
	private static int waited;
	private static boolean prepared;
	private static boolean ticking;
	private static long startNanos;
	private static boolean velocityNow;
	private static boolean forwardNow;
	private static boolean sprintKeyNow;
	private static boolean groundBefore;
	private static boolean sprintingBefore;
	private static int frameNow;
	private static double speedBefore;

	private GrimControl() {
	}

	private static List<Frame> parse(List<String> lines) {
		List<Frame> out = new ArrayList<>();
		List<List<Frame>> stack = new ArrayList<>();
		List<Integer> counts = new ArrayList<>();
		stack.add(out);
		counts.add(1);
		for (String raw : lines) {
			int hash = raw.indexOf('#');
			String line = (hash >= 0 ? raw.substring(0, hash) : raw).trim();
			if (line.isEmpty()) {
				continue;
			}
			int space = indexOfWhitespace(line);
			String head = space < 0 ? line : line.substring(0, space);
			String rest = space < 0 ? "" : line.substring(space).trim();
			List<Frame> current = stack.get(stack.size() - 1);
			if (head.equals("chat")) {
				Frame frame = new Frame();
				frame.chat = rest;
				current.add(frame);
			} else if (head.equals("repeat")) {
				stack.add(new ArrayList<Frame>());
				counts.add(Integer.parseInt(rest));
			} else if (head.equals("end")) {
				List<Frame> block = stack.remove(stack.size() - 1);
				int count = counts.remove(counts.size() - 1);
				List<Frame> parent = stack.get(stack.size() - 1);
				for (int i = 0; i < count; i++) {
					parent.addAll(block);
				}
			} else {
				int ticks = Integer.parseInt(head);
				for (int t = 0; t < ticks; t++) {
					current.add(frameOf(rest, t));
				}
			}
		}
		if (stack.size() != 1) {
			throw new IllegalStateException("repeat without end");
		}
		return out;
	}

	private static int indexOfWhitespace(String text) {
		for (int i = 0; i < text.length(); i++) {
			if (Character.isWhitespace(text.charAt(i))) {
				return i;
			}
		}
		return -1;
	}

	private static Frame frameOf(String tokens, int tick) {
		Frame frame = new Frame();
		if (tokens.isEmpty()) {
			return frame;
		}
		for (String token : tokens.split("\\s+")) {
			int eq = token.indexOf('=');
			String key = eq < 0 ? token : token.substring(0, eq);
			String value = eq < 0 ? null : token.substring(eq + 1);
			switch (key) {
				case "forward":
					frame.forward = true;
					break;
				case "back":
					frame.back = true;
					break;
				case "left":
					frame.left = true;
					break;
				case "right":
					frame.right = true;
					break;
				case "jump":
					frame.jump = true;
					break;
				case "sneak":
					frame.sneak = true;
					break;
				case "sprint":
					frame.sprint = true;
					break;
				case "lhold":
					frame.leftHold = true;
					break;
				case "rhold":
					frame.rightHold = true;
					break;
				case "lclick":
					frame.leftClick = tick % period(value) == 0;
					break;
				case "rclick":
					frame.rightClick = tick % period(value) == 0;
					break;
				case "yaw":
					frame.yaw = tick == 0 ? Float.valueOf(value) : null;
					break;
				case "pitch":
					frame.pitch = tick == 0 ? Float.valueOf(value) : null;
					break;
				case "turn":
					frame.turn = Float.parseFloat(value);
					break;
				case "aim":
					if (!"player".equals(value)) {
						throw new IllegalStateException("unknown aim " + value);
					}
					frame.aim = true;
					break;
				case "slot":
					frame.slot = tick == 0 ? Integer.valueOf(value) : null;
					break;
				default:
					throw new IllegalStateException("unknown token " + token);
			}
		}
		return frame;
	}

	private static int period(String value) {
		return value == null ? NEVER : Integer.parseInt(value);
	}

	private static float wrap(float degrees) {
		while (degrees > 180.0F) {
			degrees -= 360.0F;
		}
		while (degrees < -180.0F) {
			degrees += 360.0F;
		}
		return degrees;
	}

	private static void prepare(MinecraftClient mc) {
		try {
			frames = parse(Files.readAllLines(new File(ROUTE).toPath(), StandardCharsets.UTF_8));
			File out = new File(OUT);
			if (out.getParentFile() != null) {
				out.getParentFile().mkdirs();
			}
			log = Files.newBufferedWriter(out.toPath(), StandardCharsets.UTF_8);
		} catch (IOException e) {
			throw new IllegalStateException(e);
		}
		mc.options.viewDistance = 2;
		mc.options.hudHidden = true;
		startNanos = System.nanoTime();
		prepared = true;
		write("ctl route " + frames.size() + " ticks");
	}

	private static void write(String line) {
		try {
			log.write(line);
			log.newLine();
		} catch (IOException e) {
			throw new IllegalStateException(e);
		}
	}

	private static void finish() {
		write("ctl done");
		try {
			log.flush();
			log.close();
		} catch (IOException e) {
			throw new IllegalStateException(e);
		}
		System.exit(0);
	}

	public static void receivedVelocity(EntityVelocityUpdateS2CPacket packet) {
		MinecraftClient mc = MinecraftClient.getInstance();
		if (ROUTE != null && Thread.currentThread() == mainThread && mc.player != null
				&& packet.getId() == mc.player.getEntityId()) {
			velocityPending = true;
		}
	}

	public static void attacked() {
		if (ROUTE != null && Thread.currentThread() == mainThread) {
			attacks++;
		}
	}

	public static void beforeTick(MinecraftClient mc) {
		ticking = false;
		if (ROUTE == null || OUT == null || mc.world == null || mc.player == null) {
			return;
		}
		mainThread = Thread.currentThread();
		if (!prepared) {
			prepare(mc);
		}
		if (mc.currentScreen != null) {
			mc.setScreen(null);
		}
		mc.focused = true;
		if (waited < START_DELAY) {
			waited++;
			velocityPending = false;
			return;
		}
		if (next >= frames.size()) {
			finish();
			return;
		}
		Frame frame = frames.get(next);
		frameNow = next;
		next++;
		velocityNow = velocityPending;
		velocityPending = false;
		attacks = 0;
		groundBefore = mc.player.onGround;
		sprintingBefore = mc.player.isSprinting();
		speedBefore = speed(mc);
		forwardNow = frame.forward;
		sprintKeyNow = frame.sprint;
		ticking = true;
		if (frame.chat != null) {
			mc.getNetworkHandler().sendPacket(new ChatMessageC2SPacket(frame.chat));
		}
		if (frame.slot != null) {
			mc.player.inventory.selectedSlot = frame.slot;
		}
		steer(mc, frame);
		GameOptions o = mc.options;
		KeyBinding.setKeyPressed(o.forwardKey.getCode(), frame.forward);
		KeyBinding.setKeyPressed(o.backKey.getCode(), frame.back);
		KeyBinding.setKeyPressed(o.leftKey.getCode(), frame.left);
		KeyBinding.setKeyPressed(o.rightKey.getCode(), frame.right);
		KeyBinding.setKeyPressed(o.jumpKey.getCode(), frame.jump);
		KeyBinding.setKeyPressed(o.sneakKey.getCode(), frame.sneak);
		KeyBinding.setKeyPressed(o.sprintKey.getCode(), frame.sprint);
		KeyBinding.setKeyPressed(o.attackKey.getCode(), frame.leftHold);
		KeyBinding.setKeyPressed(o.useKey.getCode(), frame.rightHold);
		if (frame.leftClick) {
			KeyBinding.onKeyPressed(o.attackKey.getCode());
		}
		if (frame.rightClick) {
			KeyBinding.onKeyPressed(o.useKey.getCode());
		}
	}

	private static void steer(MinecraftClient mc, Frame frame) {
		float wantYaw = mc.player.yaw;
		float wantPitch = mc.player.pitch;
		if (frame.aim) {
			Entity best = null;
			double bestDistance = Double.MAX_VALUE;
			for (Entity entity : mc.world.loadedEntities) {
				if (entity instanceof PlayerEntity && entity != mc.player) {
					double distance = Math.hypot(entity.x - mc.player.x, entity.z - mc.player.z);
					if (distance < bestDistance) {
						bestDistance = distance;
						best = entity;
					}
				}
			}
			if (best != null) {
				double dx = best.x - mc.player.x;
				double dy = best.y + AIM_HEIGHT - (mc.player.y + EYE_HEIGHT);
				double dz = best.z - mc.player.z;
				wantYaw = mc.player.yaw + wrap((float) (Math.toDegrees(Math.atan2(dz, dx)) - 90.0) - mc.player.yaw);
				wantPitch = (float) -Math.toDegrees(Math.atan2(dy, Math.hypot(dx, dz)));
			}
		} else {
			if (frame.yaw != null) {
				wantYaw = mc.player.yaw + wrap(frame.yaw - mc.player.yaw);
			}
			if (frame.pitch != null) {
				wantPitch = frame.pitch;
			}
		}
		mc.player.yaw = wantYaw + frame.turn;
		mc.player.pitch = wantPitch;
	}

	private static double speed(MinecraftClient mc) {
		return mc.player.getAttributeContainer().get(EntityAttributes.GENERIC_MOVEMENT_SPEED).getValue();
	}

	public static void afterTick(MinecraftClient mc) {
		if (!ticking || mc.player == null) {
			return;
		}
		ticking = false;
		write("ctl tick " + frameNow
				+ " t_us " + (System.nanoTime() - startNanos) / 1000L
				+ " vel " + (velocityNow ? 1 : 0)
				+ " atk " + attacks
				+ " fwd " + (forwardNow ? 1 : 0)
				+ " sprintkey " + (sprintKeyNow ? 1 : 0)
				+ " ground0 " + (groundBefore ? 1 : 0)
				+ " sprinting0 " + (sprintingBefore ? 1 : 0)
				+ " ground1 " + (mc.player.onGround ? 1 : 0)
				+ " sprinting1 " + (mc.player.isSprinting() ? 1 : 0)
				+ " speed0 " + speedBefore
				+ " speed1 " + speed(mc)
				+ " pos " + mc.player.x + " " + mc.player.y + " " + mc.player.z
				+ " motion " + mc.player.velocityX + " " + mc.player.velocityY + " " + mc.player.velocityZ
				+ " yaw " + mc.player.yaw);
	}
}
