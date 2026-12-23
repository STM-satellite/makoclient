package eu.makoclient.oracle;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import net.minecraft.client.util.ScreenshotUtils;
import org.lwjgl.opengl.Display;
import io.netty.buffer.Unpooled;
import java.io.File;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.io.Reader;
import java.io.Writer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import com.mojang.authlib.GameProfile;
import eu.makoclient.oracle.mixin.ClientPlayerEntityAccessor;
import eu.makoclient.oracle.mixin.ClientPlayerInteractionManagerAccessor;
import eu.makoclient.oracle.mixin.HandledScreenAccessor;
import eu.makoclient.oracle.mixin.ScreenAccessor;
import eu.makoclient.oracle.mixin.ScreenHandlerAccessor;
import net.minecraft.block.Block;
import net.minecraft.block.AnvilBlock;
import net.minecraft.block.BlockState;
import net.minecraft.block.CraftingTableBlock;
import net.minecraft.enchantment.Enchantment;
import eu.makoclient.oracle.mixin.EntityAccessor;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.gui.screen.Screen;
import net.minecraft.client.gui.screen.ingame.HandledScreen;
import net.minecraft.client.gui.screen.ingame.SignEditScreen;
import net.minecraft.client.gui.widget.ButtonWidget;
import net.minecraft.client.sound.SoundCategory;
import net.minecraft.client.sound.SoundInstance;
import net.minecraft.client.option.GameOptions;
import net.minecraft.client.option.KeyBinding;
import net.minecraft.client.particle.Particle;
import net.minecraft.entity.Entity;
import net.minecraft.entity.FallingBlockEntity;
import net.minecraft.entity.boss.dragon.EnderDragonEntity;
import net.minecraft.entity.decoration.ItemFrameEntity;
import net.minecraft.entity.decoration.LeashKnotEntity;
import net.minecraft.entity.decoration.painting.PaintingEntity;
import net.minecraft.entity.mob.GuardianEntity;
import net.minecraft.util.math.Direction;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.ItemEntity;
import net.minecraft.entity.damage.DamageSource;
import net.minecraft.entity.attribute.AttributeModifier;
import net.minecraft.entity.attribute.EntityAttribute;
import net.minecraft.entity.attribute.EntityAttributeInstance;
import net.minecraft.entity.attribute.EntityAttributes;
import net.minecraft.entity.effect.StatusEffect;
import net.minecraft.entity.effect.StatusEffectInstance;
import net.minecraft.entity.passive.HorseBaseEntity;
import net.minecraft.entity.vehicle.BoatEntity;
import net.minecraft.entity.passive.PigEntity;
import net.minecraft.entity.projectile.FishingBobberEntity;
import net.minecraft.entity.player.ClientPlayerEntity;
import net.minecraft.entity.player.OtherClientPlayerEntity;
import net.minecraft.entity.player.PlayerAbilities;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.entity.player.ServerPlayerEntity;
import net.minecraft.inventory.Inventory;
import net.minecraft.inventory.SimpleInventory;
import net.minecraft.inventory.slot.Slot;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.nbt.NbtList;
import net.minecraft.nbt.NbtString;
import net.minecraft.network.Packet;
import net.minecraft.network.packet.c2s.play.ClickWindowC2SPacket;
import net.minecraft.network.packet.c2s.play.ClientCommandC2SPacket;
import net.minecraft.network.packet.c2s.play.ClientStatusC2SPacket;
import net.minecraft.network.packet.c2s.play.ConfirmGuiActionC2SPacket;
import net.minecraft.network.packet.c2s.play.CreativeInventoryActionC2SPacket;
import net.minecraft.network.packet.c2s.play.GuiCloseC2SPacket;
import net.minecraft.network.packet.c2s.play.HandSwingC2SPacket;
import net.minecraft.network.packet.c2s.play.PlayerInteractEntityC2SPacket;
import net.minecraft.network.packet.c2s.play.PlayerActionC2SPacket;
import net.minecraft.network.packet.c2s.play.PlayerInteractBlockC2SPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.network.packet.c2s.play.UpdateSelectedSlotC2SPacket;
import net.minecraft.network.packet.c2s.play.PlayerInputC2SPacket;
import net.minecraft.network.packet.c2s.play.PlayerMoveC2SPacket;
import net.minecraft.network.packet.c2s.play.UpdatePlayerAbilitiesC2SPacket;
import net.minecraft.network.packet.s2c.play.BlockUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityS2CPacket;
import net.minecraft.network.packet.s2c.play.ChatMessageS2CPacket;
import net.minecraft.network.packet.s2c.play.ChunkDeltaUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.CloseScreenS2CPacket;
import net.minecraft.network.packet.s2c.play.ConfirmGuiActionS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket;
import net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityStatusEffectS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityStatusS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityAnimationS2CPacket;
import net.minecraft.network.packet.s2c.play.ExplosionS2CPacket;
import net.minecraft.network.packet.s2c.play.GameStateChangeS2CPacket;
import net.minecraft.network.packet.s2c.play.HealthUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.InventoryS2CPacket;
import net.minecraft.network.packet.s2c.play.OpenScreenS2CPacket;
import net.minecraft.network.packet.s2c.play.ScreenHandlerPropertyUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.ScreenHandlerSlotUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.HeldItemChangeS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerAbilitiesS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerPositionLookS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerRespawnS2CPacket;
import net.minecraft.screen.NamedScreenHandlerFactory;
import net.minecraft.screen.ScreenHandler;
import net.minecraft.server.integrated.IntegratedServer;
import net.minecraft.server.world.ServerWorld;
import net.minecraft.text.TranslatableText;
import net.minecraft.util.hit.BlockHitResult;
import net.minecraft.util.math.BlockPos;
import net.minecraft.world.LightType;
import net.minecraft.world.level.LevelProperties;
import net.minecraft.util.math.Box;
import net.minecraft.util.math.Vec3d;
import net.minecraft.world.border.WorldBorder;
import net.minecraft.world.explosion.Explosion;
import net.minecraft.world.level.LevelGeneratorType;
import net.minecraft.world.level.LevelInfo;

public final class Oracle {
	private static final Oracle INSTANCE = new Oracle();
	private static final String WORLD = "mako-oracle";
	/** Superflat preset with no layers; the biome id comes from -PoracleBiome (1, plains, when absent). */
	private static final String VOID_PRESET = "3;minecraft:air;" + System.getProperty("mako.oracle.biome", "1") + ";";
	private static final int MAX_WAIT_TICKS = 400;
	private static final int FIRST_ENTITY_ID = 90000;

	private enum Phase { BOOT, WAIT_WORLD, SETUP, WAIT_SETUP, SETTLE, RUN, DONE }

	private final Gson gson = new GsonBuilder().disableHtmlEscaping().create();
	private final List<File> scenarioFiles = new ArrayList<>();
	private final File outDir;
	private final boolean shots = Boolean.getBoolean("mako.oracle.shots");
	private final boolean enabled;
	private final String outlineOut = System.getProperty("mako.oracle.outlines");

	private Phase phase = Phase.BOOT;
	private int index = -1;
	private Scenario scenario;
	private Scenario previous;
	private int waited;
	private int settled;
	private int tick;
	private List<Map<String, Object>> trace;
	private Input current;
	private float yaw;
	private float pitch;
	private List<Map<String, Object>> packets = new ArrayList<>();
	private Packet<?> lastSent;
	private boolean capturing;
	private final List<Entity> targets = new ArrayList<>();
	private Entity mounted;
	private Map<String, Object> attachRecord;
	private final List<Integer> spawnedEntities = new ArrayList<>();
	private List<Map<String, Object>> boxes;
	private boolean combat;
	private boolean focused;
	private LevelInfo.GameMode modeNow = LevelInfo.GameMode.SURVIVAL;
	private boolean abilitiesTouched;
	private boolean borderTouched;
	private final List<Object[]> modifiersAdded = new ArrayList<>();
	private ItemStack lastHeld;
	private Thread tickThread;
	private List<Map<String, Object>> received = new ArrayList<>();
	private int setupDelay;
	private Boolean shiftNow;
	private Boolean controlNow;
	private Screen lastScreen;
	private List<Map<String, Object>> sounds = new ArrayList<>();
	private List<List<Integer>> velocityUpdates = new ArrayList<>();
	private boolean inSoundPacket;
	private final List<Particle> spawned = new ArrayList<>();
	private List<Map<String, Object>> births = new ArrayList<>();

	public static Oracle get() {
		return INSTANCE;
	}

	private Oracle() {
		String scenarios = System.getProperty("mako.oracle.scenarios");
		String out = System.getProperty("mako.oracle.out");
		enabled = scenarios != null && out != null;
		outDir = out == null ? null : new File(out);
		if (enabled) {
			File[] files = new File(scenarios).listFiles((dir, name) -> name.endsWith(".json"));
			if (files == null) {
				throw new IllegalStateException("no scenario directory: " + scenarios);
			}
			Arrays.sort(files);
			scenarioFiles.addAll(Arrays.asList(files));
			outDir.mkdirs();
			log("loaded " + scenarioFiles.size() + " scenarios");
		}
	}

	private static boolean outlineShown(MinecraftClient mc) {
		try {
			java.lang.reflect.Method method = net.minecraft.client.render.GameRenderer.class.getDeclaredMethod("shouldRenderBlockOutline");
			method.setAccessible(true);
			return (Boolean) method.invoke(mc.gameRenderer);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
	}

	public void beforeTick(MinecraftClient mc) {
		if (!enabled) {
			return;
		}
		tickThread = Thread.currentThread();
		switch (phase) {
			case BOOT:
				boot(mc);
				break;
			case WAIT_WORLD:
				if (mc.player != null && mc.world != null && serverPlayer(mc) != null) {
					IntegratedServer world = mc.getServer();
					world.submit(() -> {
						ServerWorld overworld = world.getWorld(0);
						overworld.getGameRules().setGameRule("doMobSpawning", "false");
						overworld.getGameRules().setGameRule("doDaylightCycle", "false");
						overworld.setTimeOfDay(6000L);
					});
					ChatItemProbe.record(mc);
					if (outlineOut != null) {
						OutlineProbe.record(mc, outlineOut);
					}
					if (Dump.target() != null) {
						Dump.run(mc);
					}
					next(mc);
				}
				break;
			case SETUP:
				if (setupDelay > 0) {
					setupDelay--;
				} else {
					setup(mc);
				}
				break;
			case SETTLE:
				pinRotation(mc);
				break;
			case RUN:
				runEvents(mc);
				applyInput(mc, scenario.inputAt(tick));
				if (combat) {
					mc.focused = true;
					boxes = targetBoxes();
				}
				capturing = true;
				break;
			default:
				releaseKeys(mc);
				break;
		}
	}

	public void afterTick(MinecraftClient mc) {
		if (!enabled) {
			return;
		}
		switch (phase) {
			case WAIT_SETUP:
				clearServerEntities(mc);
				if (++waited > MAX_WAIT_TICKS) {
					fail(mc, "scenario setup did not reach the client");
				} else if (setupVisible(mc)) {
					Creative.reset(mc);
					phase = Phase.SETTLE;
					settled = 0;
					yaw = scenario.start.yaw;
					pitch = scenario.start.pitch;
					pinRotation(mc);
					spawnTargets(mc);
					spawnMount(mc);
				}
				break;
			case SETTLE:
				clearServerEntities(mc);
				if (removeStrayClientEntities(mc)) {
					log("a late entity reached the client during setup of " + scenario.name + ", setting up again");
					setup(mc);
				} else if (++settled >= scenario.settle) {
					trace = new ArrayList<>();
					Map<String, Object> initial = snapshot(mc.player, -1, scenario.fall);
					Box bounds = mc.player.getBoundingBox();
					initial.put("bounds", Arrays.asList(bits(bounds.minX), bits(bounds.minY), bits(bounds.minZ),
							bits(bounds.maxX), bits(bounds.maxY), bits(bounds.maxZ)));
					ClientPlayerEntityAccessor sent = (ClientPlayerEntityAccessor) mc.player;
					Map<String, Object> last = new LinkedHashMap<>();
					last.put("x", bits(sent.makoLastX()));
					last.put("y", bits(sent.makoLastY()));
					last.put("z", bits(sent.makoLastZ()));
					last.put("yaw", Integer.toHexString(Float.floatToRawIntBits(sent.makoLastYaw())));
					last.put("pitch", Integer.toHexString(Float.floatToRawIntBits(sent.makoLastPitch())));
					last.put("ticks_since_position", sent.makoTicksSincePosition());
					last.put("sprinting", sent.makoLastSprinting());
					last.put("sneaking", sent.makoLastSneaking());
					initial.put("last_sent", last);
					initial.put("entity_id", mc.player.getEntityId());
					if (mounted != null) {
						initial.put("vehicle", vehicleState(mounted));
					}
					initial.put("effects", effectsState(mc.player));
					initial.put("attributes", attributesState(mc.player, false));
					initial.put("abilities", abilitiesState(mc.player));
					if (scenario.wire) {
						initial.put("air_speed", Integer.toHexString(Float.floatToRawIntBits(mc.player.flyingSpeed)));
					}
					if (scenario.windows()) {
						initial.put("ui", uiState(mc));
					}
					if (scenario.sounds) {
						EntityAccessor entity = (EntityAccessor) mc.player;
						Map<String, Object> sound = new LinkedHashMap<>();
						sound.put("step_distance", Integer.toHexString(Float.floatToRawIntBits(entity.makoStepDistance())));
						sound.put("next_step", entity.makoNextStep());
						sound.put("in_water", entity.makoTouchingWater());
						sound.put("fall_distance", Integer.toHexString(Float.floatToRawIntBits(mc.player.fallDistance)));
						initial.put("sound_state", sound);
					}
					trace.add(initial);
					lastHeld = mc.player.inventory.getInvStack(mc.player.inventory.selectedSlot);
					tick = 0;
					spawned.clear();
					births = new ArrayList<>();
					received = new ArrayList<>();
					sounds = new ArrayList<>();
					velocityUpdates = new ArrayList<>();
					packets = new ArrayList<>();
					capturing = true;
					phase = Phase.RUN;
				}
				break;
			case RUN:
				if (!mc.player.isAlive() && !scenario.allowDeath) {
					fail(mc, "player died");
					break;
				}
				capturing = false;
				Map<String, Object> state = snapshot(mc.player, tick, scenario.fall);
				state.put("packets", packets);
				if (mc.currentScreen instanceof SignEditScreen) {
					state.put("sign_editor", true);
				}
				if (scenario.sounds) {
					state.put("sounds", sounds);
					sounds = new ArrayList<>();
				}
				if (scenario.fall || scenario.wire && !velocityUpdates.isEmpty()) {
					state.put("velocity_updates", velocityUpdates);
					velocityUpdates = new ArrayList<>();
				}
				if (scenario.probe.length > 0) {
					List<Integer> probed = new ArrayList<>();
					for (int[] at : scenario.probe) {
						BlockState probeState = mc.world.getBlockState(new BlockPos(at[0], at[1], at[2]));
						Block probeBlock = probeState.getBlock();
						probed.add(Block.getIdByBlock(probeBlock) << 4 | probeBlock.getData(probeState));
					}
					state.put("probe", probed);
				}
				if (scenario.lightProbe.length > 0) {
					List<List<Integer>> lights = new ArrayList<>();
					for (int[] at : scenario.lightProbe) {
						BlockPos lightPos = new BlockPos(at[0], at[1], at[2]);
						List<Integer> one = new ArrayList<>();
						one.add(mc.world.getLightAtPos(LightType.SKY, lightPos));
						one.add(mc.world.getLightAtPos(LightType.BLOCK, lightPos));
						lights.add(one);
					}
					state.put("light", lights);
				}
				if (scenario.windows()) {
					state.put("ui", uiState(mc));
				}
				if (scenario.windows() || scenario.sounds) {
					state.put("received", received);
					received = new ArrayList<>();
				}
				if (scenario.usesItems()) {
					ItemStack stack = mc.player.inventory.getInvStack(mc.player.inventory.selectedSlot);
					Map<String, Object> held = new LinkedHashMap<>();
					held.put("item", stack == null ? -1 : Item.getRawId(stack.getItem()));
					held.put("count", stack == null ? 0 : stack.count);
					held.put("damage", stack == null ? 0 : stack.getData());
					state.put("held", held);
					state.put("using", mc.player.isUsingItem());
					state.put("use_ticks", mc.player.getItemUseTicks());
					state.put("food", mc.player.getHungerManager().getFoodLevel());
					state.put("received", received);
					received = new ArrayList<>();
				}
				if (mounted != null) {
					state.put("vehicle", vehicleState(mounted));
				}
				if (scenario.wire) {
					state.put("effects", effectsState(mc.player));
					state.put("attributes", attributesState(mc.player, true));
					state.put("abilities", abilitiesState(mc.player));
					state.put("air_speed", Integer.toHexString(Float.floatToRawIntBits(mc.player.flyingSpeed)));
					state.put("keys", scenario.keysAt(tick));
				}
				if (scenario.wire && !scenario.windows() && !scenario.usesItems() && !scenario.projectiles) {
					state.put("received", received);
					received = new ArrayList<>();
				}
				if (scenario.projectiles) {
					state.put("projectiles", projectiles(mc));
					if (!scenario.usesItems()) {
						state.put("received", received);
						received = new ArrayList<>();
					}
				}
				if (!scenario.events.isEmpty()) {
					ItemStack held = mc.player.inventory.getInvStack(mc.player.inventory.selectedSlot);
					state.put("selected", mc.player.inventory.selectedSlot);
					state.put("stack_changed", held != lastHeld);
					lastHeld = held;
				}
				if (scenario.particles()) {
					state.put("spawned", births);
					births = new ArrayList<>();
					List<Map<String, Object>> alive = new ArrayList<>();
					for (int i = 0; i < spawned.size(); i++) {
						Particle particle = spawned.get(i);
						alive.add(particle == null ? null : ParticleProbe.state(particle, false));
						if (particle != null && particle.removed) {
							spawned.set(i, null);
						}
					}
					state.put("particles", alive);
				}
				if (scenario.hitParticles) {
					state.put("hit_particles", births);
					births = new ArrayList<>();
				}
				if (combat) {
					state.put("entities", boxes);
					state.put("target", target(mc.result));
				}
				if (scenario.adventure) {
					state.put("outline", outlineShown(mc));
				}
				trace.add(state);
				tick++;
				packets = new ArrayList<>();
				if (shots) {
					String shot = scenario.screenshotAt(tick - 1);
					if (shot != null) {
						takeShot(mc, scenario.name + "-" + shot);
					}
				}
				capturing = tick < scenario.totalTicks();
				if (tick >= scenario.totalTicks()) {
					releaseKeys(mc);
					if (mc.currentScreen != null) {
						mc.player.closeHandledScreen();
						setupDelay = 10;
					}
					mc.focused = focused;
					removeTargets(mc);
					removeMount(mc);
					write();
					next(mc);
				}
				break;
			default:
				break;
		}
	}

	public boolean rawKey(int key) {
		if (enabled && phase == Phase.RUN) {
			if (key == org.lwjgl.input.Keyboard.KEY_LSHIFT || key == org.lwjgl.input.Keyboard.KEY_RSHIFT) {
				return Boolean.TRUE.equals(shiftNow);
			}
			return false;
		}
		return org.lwjgl.input.Keyboard.isKeyDown(key);
	}

	public Boolean shiftOverride() {
		return enabled && phase == Phase.RUN ? Boolean.valueOf(Boolean.TRUE.equals(shiftNow)) : null;
	}

	public Boolean controlOverride() {
		return enabled && phase == Phase.RUN ? Boolean.valueOf(Boolean.TRUE.equals(controlNow)) : null;
	}

	public boolean screenInput(Screen screen) {
		if (!enabled || phase != Phase.RUN || !(screen instanceof HandledScreen)) {
			return false;
		}
		MinecraftClient mc = MinecraftClient.getInstance();
		for (Scenario.Event event : scenario.events) {
			if (event.tick == tick && event.ui != null && event.ui.open == null && mc.currentScreen == screen) {
				ui(mc, (HandledScreen) screen, event.ui);
			}
		}
		return true;
	}

	private void ui(MinecraftClient mc, HandledScreen screen, Scenario.Ui action) {
		HandledScreenAccessor accessor = (HandledScreenAccessor) screen;
		shiftNow = action.shift;
		controlNow = action.ctrl;
		try {
			if (action.scroll != null) {
				Creative.scroll(screen, action.scroll);
			} else if (action.mouse != null) {
				int[] at = action.at != null
						? new int[] {accessor.makoX() + action.at[0], accessor.makoY() + action.at[1]}
						: slotPosition(screen, action.slot);
				if ("press".equals(action.mouse)) {
					accessor.makoClicked(at[0], at[1], action.button);
				} else if ("drag".equals(action.mouse)) {
					accessor.makoDragged(at[0], at[1], action.button, 100L);
				} else if ("release".equals(action.mouse)) {
					accessor.makoReleased(at[0], at[1], action.button);
				} else {
					throw new IllegalStateException("unknown mouse action " + action.mouse);
				}
			} else if (action.key != null) {
				Slot focus = action.hover == null || action.hover < 0 ? null : screen.screenHandler.slots.get(action.hover);
				accessor.makoFocus(focus);
				accessor.makoKey(action.ch == null || action.ch.isEmpty() ? '\0' : action.ch.charAt(0), action.key);
				accessor.makoFocus(null);
			} else if (action.close != null) {
				accessor.makoKey('\0', 1);
			}
		} finally {
			shiftNow = null;
			controlNow = null;
		}
	}

	private static int[] slotPosition(HandledScreen screen, Integer slot) {
		HandledScreenAccessor accessor = (HandledScreenAccessor) screen;
		if (slot == null || slot < 0) {
			return new int[] {1, 1};
		}
		Slot target = screen.screenHandler.slots.get(slot);
		return new int[] {accessor.makoX() + target.x + 8, accessor.makoY() + target.y + 8};
	}

	private Map<String, Object> uiState(MinecraftClient mc) {
		Map<String, Object> ui = new LinkedHashMap<>();
		Screen screen = mc.currentScreen;
		ui.put("screen", screen == null ? null : screen.getClass().getSimpleName());
		ScreenHandler handler = mc.player.openScreenHandler;
		ui.put("window", handler.syncId);
		ui.put("cursor", stackWire(mc.player.inventory.getCursorStack()));
		List<String> slots = new ArrayList<>();
		for (Slot slot : handler.slots) {
			slots.add(stackWire(slot.getStack()));
		}
		ui.put("slots", slots);
		Creative.state(screen, ui);
		if (screen instanceof HandledScreen && screen != lastScreen) {
			HandledScreenAccessor accessor = (HandledScreenAccessor) screen;
			Map<String, Object> gui = new LinkedHashMap<>();
			gui.put("width", accessor.makoWidth());
			gui.put("height", accessor.makoHeight());
			List<List<Integer>> positions = new ArrayList<>();
			for (Slot slot : handler.slots) {
				positions.add(Arrays.asList(slot.x, slot.y));
			}
			gui.put("slots", positions);
			ui.put("gui", gui);
		}
		lastScreen = screen;
		return ui;
	}

	static String wire(ItemStack stack) {
		return stackWire(stack);
	}

	private static String stackWire(ItemStack stack) {
		PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
		buf.writeItemStack(stack);
		return hex(buf);
	}

	private static String packetWire(Packet<?> packet) {
		PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
		try {
			packet.write(buf);
		} catch (IOException e) {
			throw new IllegalStateException(e);
		}
		return hex(buf);
	}

	private static String hex(PacketByteBuf buf) {
		byte[] bytes = new byte[buf.readableBytes()];
		buf.getBytes(buf.readerIndex(), bytes);
		StringBuilder hex = new StringBuilder();
		for (byte b : bytes) {
			hex.append(String.format("%02x", b));
		}
		return hex.toString();
	}

	/** Saves the game's current frame and the state it was drawn in, for the comparison with our client. */
	private void takeShot(MinecraftClient mc, String name) {
		File shotDir = new File(outDir, "screenshots");
		shotDir.mkdirs();
		ScreenshotUtils.saveScreenshot(outDir, name + ".png", Display.getWidth(), Display.getHeight(), mc.getFramebuffer());
		Map<String, Object> info = new LinkedHashMap<>();
		info.put("x", mc.player.x);
		info.put("y", mc.player.y);
		info.put("z", mc.player.z);
		info.put("yaw", mc.player.yaw);
		info.put("pitch", mc.player.pitch);
		info.put("fov", mc.options.fov);
		info.put("gui_scale", mc.options.guiScale);
		info.put("time", mc.world.getTimeOfDay());
		info.put("raining", mc.world.isRaining());
		info.put("thundering", mc.world.isThundering());
		info.put("width", Display.getWidth());
		info.put("height", Display.getHeight());
		try {
			Files.write(new File(shotDir, name + ".json").toPath(), new Gson().toJson(info).getBytes(StandardCharsets.UTF_8));
		} catch (IOException e) {
			throw new UncheckedIOException(e);
		}
		log("screenshot " + name);
	}

	private void boot(MinecraftClient mc) {
		if (mc.world != null || mc.currentScreen == null) {
			return;
		}
		GameOptions options = mc.options;
		options.pauseOnLostFocus = false;
		options.setSoundVolume(SoundCategory.MASTER, 0.0F);
		if (shots) {
			// Fixed look for screenshots: GUI scale 2, FOV 70, smooth lighting maximum, fancy graphics, no bobbing.
			options.guiScale = 2;
			options.fov = 70.0F;
			options.ao = 2;
			options.fancyGraphics = true;
			options.bobView = false;
			options.viewDistance = 8;
		}
		File saves = new File(mc.runDirectory, "saves/" + WORLD);
		deleteTree(saves);
		LevelInfo info = new LevelInfo(0L, LevelInfo.GameMode.SURVIVAL, false, false, LevelGeneratorType.FLAT)
				.setGeneratorOptions(VOID_PRESET);
		mc.startIntegratedServer(WORLD, WORLD, info);
		phase = Phase.WAIT_WORLD;
		log("creating oracle world");
	}

	/** Sets the cloud option (an int, 0 off or 2 fancy, or a boolean, depending on the mapping) by name. */
	private void setClouds(GameOptions options, boolean on) {
		for (java.lang.reflect.Field field : GameOptions.class.getFields()) {
			if (!field.getName().toLowerCase().contains("cloud")) {
				continue;
			}
			try {
				if (field.getType() == int.class) {
					field.setInt(options, on ? 2 : 0);
				} else if (field.getType() == boolean.class) {
					field.setBoolean(options, on);
				} else {
					continue;
				}
				log("cloud option " + field.getName() + " = " + on);
			} catch (IllegalAccessException e) {
				log("cloud option " + field.getName() + " not writable");
			}
		}
	}

	private void next(MinecraftClient mc) {
		previous = scenario;
		index++;
		if (index >= scenarioFiles.size()) {
			phase = Phase.DONE;
			log("all scenarios recorded");
			mc.scheduleStop();
			return;
		}
		File file = scenarioFiles.get(index);
		try (Reader reader = Files.newBufferedReader(file.toPath(), StandardCharsets.UTF_8)) {
			scenario = gson.fromJson(reader, Scenario.class);
		} catch (IOException e) {
			throw new IllegalStateException("cannot read " + file, e);
		}
		scenario.validate(file.getName());
		combat = scenario.combat();
		focused = mc.focused;
		log("scenario " + scenario.name);
		phase = Phase.SETUP;
	}

	private void setup(MinecraftClient mc) {
		IntegratedServer server = mc.getServer();
		if (!mc.player.isAlive()) {
			mc.player.requestRespawn();
			return;
		}
		Scenario clear = previous;
		Scenario target = scenario;
		phase = Phase.WAIT_SETUP;
		waited = 0;
		ClientPlayerInteractionManagerAccessor digging = (ClientPlayerInteractionManagerAccessor) mc.interactionManager;
		digging.makoSetBreaking(false);
		digging.makoSetCooldown(0);
		digging.makoSetProgress(0.0F);
		digging.makoSetBreakingPos(new BlockPos(-1, -1, -1));
		mc.player.inventory.selectedSlot = target.selected;
		if (shots) {
			mc.options.hudHidden = !target.shotHud;
			mc.options.particle = target.shotParticles ? 0 : 2;
		}
		if (mc.currentScreen != null) {
			mc.player.closeHandledScreen();
		}
		mc.player.inventory.setCursorStack(null);
		for (StatusEffectInstance effect : new ArrayList<>(mc.player.getStatusEffectInstances())) {
			mc.player.removeEffect(effect.getEffectId());
		}
		if (target.fall) {
			mc.player.fallDistance = 0.0F;
		}
		((ScreenHandlerAccessor) mc.player.playerScreenHandler).makoSetActionId((short) 0);
		server.submit(() -> {
			ServerWorld world = server.getWorld(0);
			if (clear != null) {
				for (Scenario.Box box : clear.blocks) {
					fill(world, box, Block.getById(0).getDefaultState());
				}
				if (clear.probe.length > 0) {
					Scenario.Box area = new Scenario.Box();
					area.from = new int[] {-4, 4, -3};
					area.to = new int[] {4, 12, 8};
					fill(world, area, Block.getById(0).getDefaultState());
				}
			}
			for (Scenario.Box box : target.blocks) {
				fill(world, box, Block.getById(box.id).stateFromData(box.meta));
			}
			for (Scenario.SignText sign : target.signs) {
				placeSign(server, sign);
			}
			if (shots) {
				world.setTimeOfDay(target.time == null ? 6000L : target.time);
				MinecraftClient.getInstance().options.viewDistance = target.viewDistance == null ? 8 : target.viewDistance;
				setClouds(MinecraftClient.getInstance().options, target.clouds == null || target.clouds);
				GameOptions look = MinecraftClient.getInstance().options;
				boolean fancy = target.fancy == null || target.fancy;
				int ao = target.ao == null ? 2 : target.ao;
				if (look.fancyGraphics != fancy || look.ao != ao) {
					look.fancyGraphics = fancy;
					look.ao = ao;
					MinecraftClient.getInstance().submit(() -> MinecraftClient.getInstance().worldRenderer.reload());
				}
				LevelProperties levelProperties = world.getLevelProperties();
				boolean wet = !target.weather.equals("clear");
				levelProperties.setRaining(wet);
				levelProperties.setRainTime(wet ? 1000000 : 0);
				levelProperties.setThundering(target.weather.equals("thunder"));
				levelProperties.setThunderTime(target.weather.equals("thunder") ? 1000000 : 0);
			}
			ServerPlayerEntity player = server.getPlayerManager().getPlayers().get(0);
			if (player.vehicle != null) {
				player.startRiding(null);
			}
			player.getHungerManager().setFoodLevel(target.food);
			player.setHealth(20.0F);
			if (target.fall) {
				player.fallDistance = 0.0F;
			}
			player.extinguish();
			player.clearStatusEffects();
			for (Object[] added : modifiersAdded) {
				EntityAttributeInstance instance = player.getAttributeContainer().get((EntityAttribute) added[0]);
				instance.method_6193((AttributeModifier) added[1]);
			}
			modifiersAdded.clear();
			player.addStatusEffect(new StatusEffectInstance(StatusEffect.FIRE_RESISTANCE.getId(), 1000000, 0, false, false));
			for (Scenario.Effect effect : target.effects) {
				player.addStatusEffect(new StatusEffectInstance(effect.id, effect.duration, effect.amplifier, false, false));
			}
			if (player.openScreenHandler != player.playerScreenHandler) {
				player.closeOpenedScreenHandler();
			}
			player.inventory.clear();
			player.inventory.setCursorStack(null);
			for (int i = 0; i < 5; i++) {
				player.playerScreenHandler.getSlot(i).setStack(null);
			}
			player.playerScreenHandler.sendContentUpdates();
			world.setBlockState(CONTAINER_AT, Block.getById(0).getDefaultState());
			for (Entity entity : new ArrayList<>(world.loadedEntities)) {
				if (!(entity instanceof PlayerEntity)) {
					entity.remove();
				}
			}
			for (Scenario.Stack stack : target.inventory) {
				player.playerScreenHandler.getSlot(stack.slot).setStack(stack(stack));
			}
			for (Scenario.Stack stack : target.hotbar) {
				player.inventory.setInvStack(stack.slot, stack(stack));
			}
			for (Scenario.Stack stack : target.armor) {
				player.inventory.armor[stack.slot] = stack(stack);
			}
			LevelInfo.GameMode mode = target.adventure ? LevelInfo.GameMode.ADVENTURE
					: target.spectator ? LevelInfo.GameMode.SPECTATOR
					: target.creative ? LevelInfo.GameMode.CREATIVE : LevelInfo.GameMode.SURVIVAL;
			if (mode != modeNow || abilitiesTouched) {
				player.interactionManager.setGameMode(mode);
				player.abilities.setFlySpeed(0.05F);
				player.abilities.setWalkSpeed(0.1F);
				player.networkHandler.sendPacket(new GameStateChangeS2CPacket(3, (float) mode.getId()));
				player.networkHandler.sendPacket(new PlayerAbilitiesS2CPacket(player.abilities));
				modeNow = mode;
				abilitiesTouched = false;
			}
			if (borderTouched) {
				WorldBorder border = world.getWorldBorder();
				border.setCenter(0.0, 0.0);
				border.setSize(6.0E7);
				borderTouched = false;
			}
			player.networkHandler.requestTeleport(target.start.x, target.start.y, target.start.z,
					target.start.yaw, target.start.pitch);
		});
	}

	private void runEvents(MinecraftClient mc) {
		for (Scenario.Event event : scenario.events) {
			if (event.tick != tick) {
				continue;
			}
			IntegratedServer server = mc.getServer();
			if (event.hitAnimation != null) {
				mc.getNetworkHandler().onEntityAnimation(
						new EntityAnimationS2CPacket(targets.get(0), event.hitAnimation));
			}
			if (event.fallingHit != null) {
				mc.player.fallDistance = event.fallingHit ? 2.0F : 0.0F;
				mc.player.onGround = !event.fallingHit;
				mc.interactionManager.attackEntity(mc.player, targets.get(0));
			}
			if (event.damage != null) {
				float amount = event.damage;
				server.submit(() -> serverPlayer(mc).damage(DamageSource.MAGIC, amount));
			}
			if (event.setBlocks != null) {
				List<Scenario.Box> changes = event.setBlocks;
				server.submit(() -> {
					ServerWorld world = server.getWorld(0);
					for (Scenario.Box box : changes) {
						fill(world, box, Block.getById(box.id).stateFromData(box.meta));
					}
				});
			}
			if (event.explosion != null) {
				Scenario.Blast blast = event.explosion;
				mc.getNetworkHandler().onExplosion(new ExplosionS2CPacket(blast.at[0], blast.at[1], blast.at[2],
						blast.radius, Collections.emptyList(), new Vec3d(0.0, 0.0, 0.0)));
				server.submit(() -> new Explosion(server.getWorld(0), serverPlayer(mc), blast.at[0], blast.at[1],
						blast.at[2], blast.radius, Collections.emptyList()).affectWorld(true));
			}
			if (event.ui != null && "button".equals(event.ui.open) && mc.currentScreen != null) {
				for (ButtonWidget button : ((ScreenAccessor) mc.currentScreen).makoButtons()) {
					if (button.visible && button.active) {
						button.playDownSound(mc.getSoundManager());
						break;
					}
				}
			}
			if (event.replace != null) {
				Scenario.Stack spec = event.replace;
				server.submit(() -> serverPlayer(mc).inventory.setInvStack(spec.slot, stack(spec)));
			}
			if (event.heldSlot != null) {
				int slot = event.heldSlot;
				server.submit(() -> {
					ServerPlayerEntity player = serverPlayer(mc);
					if (slot >= 0) {
						player.inventory.selectedSlot = slot;
					}
					player.networkHandler.sendPacket(new HeldItemChangeS2CPacket(slot));
				});
			}
			if (event.ui != null && "inventory".equals(event.ui.open)) {
				KeyBinding.onKeyPressed(mc.options.inventoryKey.getCode());
			}
			if (event.open != null) {
				Scenario.Window window = event.open;
				server.submit(() -> openWindow(server, mc, window));
			}
			if (event.set != null) {
				Scenario.Stack spec = event.set;
				server.submit(() -> {
					ServerPlayerEntity player = serverPlayer(mc);
					ScreenHandler handler = spec.container ? player.openScreenHandler : player.playerScreenHandler;
					ItemStack value = spec.item < 0 ? null : stack(spec);
					handler.getSlot(spec.slot).setStack(value);
					if (spec.silent) {
						handler.trackedStacks.set(spec.slot, value == null ? null : value.copy());
					}
				});
			}
			if (event.serverClose) {
				server.submit(() -> serverPlayer(mc).closeHandledScreen());
			}
			if (event.particle != null) {
				Scenario.Spawn spawn = event.particle;
				for (int i = 0; i < spawn.repeat; i++) {
					Particle particle = mc.particleManager.addParticle(spawn.id, spawn.at[0], spawn.at[1], spawn.at[2],
							spawn.velocity[0], spawn.velocity[1], spawn.velocity[2], spawn.data);
					if (particle == null) {
						throw new IllegalStateException("particle " + spawn.id + " has no factory");
					}
					spawned.add(particle);
					births.add(ParticleProbe.state(particle, true));
				}
			}
			if (event.effect != null) {
				Scenario.Effect effect = event.effect;
				server.submit(() -> serverPlayer(mc).addStatusEffect(
						new StatusEffectInstance(effect.id, effect.duration, effect.amplifier, false, false)));
			}
			if (event.rawEffect != null) {
				Scenario.Effect effect = event.rawEffect;
				server.submit(() -> {
					ServerPlayerEntity player = serverPlayer(mc);
					player.networkHandler.sendPacket(new EntityStatusEffectS2CPacket(player.getEntityId(),
							new StatusEffectInstance(effect.id, effect.duration, effect.amplifier, false, false)));
				});
			}
			if (event.removeEffect != null) {
				int id = event.removeEffect;
				server.submit(() -> serverPlayer(mc).removeEffect(id));
			}
			if (event.abilities != null) {
				Scenario.Abilities spec = event.abilities;
				abilitiesTouched = true;
				server.submit(() -> {
					ServerPlayerEntity player = serverPlayer(mc);
					PlayerAbilities abilities = player.abilities;
					if (spec.allow != null) {
						abilities.allowFlying = spec.allow;
					}
					if (spec.flying != null) {
						abilities.flying = spec.flying;
					}
					if (spec.flySpeed != null) {
						abilities.setFlySpeed(spec.flySpeed);
					}
					if (spec.walkSpeed != null) {
						abilities.setWalkSpeed(spec.walkSpeed);
					}
					if (spec.invulnerable != null) {
						abilities.invulnerable = spec.invulnerable;
					}
					player.networkHandler.sendPacket(new PlayerAbilitiesS2CPacket(abilities));
				});
			}
			if (event.border != null) {
				Scenario.Edge spec = event.border;
				borderTouched = true;
				server.submit(() -> {
					WorldBorder border = server.getWorld(0).getWorldBorder();
					if (spec.center != null) {
						border.setCenter(spec.center[0], spec.center[1]);
					}
					if (spec.size != null) {
						border.setSize(spec.size);
					}
				});
			}
			if (event.attribute != null) {
				Scenario.Attribute spec = event.attribute;
				EntityAttribute attribute = "health".equals(spec.name) ? EntityAttributes.GENERIC_MAX_HEALTH
						: EntityAttributes.GENERIC_MOVEMENT_SPEED;
				AttributeModifier modifier = new AttributeModifier(UUID.fromString(spec.uuid), "oracle", spec.amount,
						spec.operation);
				server.submit(() -> {
					EntityAttributeInstance instance = serverPlayer(mc).getAttributeContainer().get(attribute);
					if (spec.remove) {
						instance.method_6193(modifier);
					} else {
						instance.addModifier(modifier);
						modifiersAdded.add(new Object[] {attribute, modifier});
					}
				});
			}
			if (event.mount != null) {
				server.submit(() -> {
					ServerPlayerEntity player = serverPlayer(mc);
					double above = event.mountAbove != null ? event.mountAbove : -0.2;
					BoatEntity boat = new BoatEntity(player.world, player.x, player.y + above, player.z);
					player.world.spawnEntity(boat);
					player.startRiding(boat);
				});
			}
			if (event.selfSwing != null) {
				server.submit(() -> {
					ServerPlayerEntity player = serverPlayer(mc);
					player.networkHandler.sendPacket(new EntityAnimationS2CPacket(player, 0));
				});
			}
			if (event.dismount != null) {
				server.submit(() -> serverPlayer(mc).startRiding(null));
			}
			if (event.gamemode != null) {
				LevelInfo.GameMode mode = LevelInfo.GameMode.byName(event.gamemode);
				abilitiesTouched = true;
				modeNow = mode;
				server.submit(() -> {
					ServerPlayerEntity player = serverPlayer(mc);
					player.interactionManager.setGameMode(mode);
					player.networkHandler.sendPacket(new GameStateChangeS2CPacket(3, (float) mode.getId()));
					player.networkHandler.sendPacket(new PlayerAbilitiesS2CPacket(player.abilities));
				});
			}
			if (event.clientEffect != null) {
				Scenario.Effect effect = event.clientEffect;
				mc.player.addStatusEffect(new StatusEffectInstance(effect.id, effect.duration, effect.amplifier, false, false));
			}
			if (event.serverRespawn != null) {
				PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
				buf.writeInt(event.serverRespawn);
				buf.writeByte(1);
				buf.writeByte(0);
				buf.writeString("flat");
				PlayerRespawnS2CPacket packet = new PlayerRespawnS2CPacket();
				try {
					packet.read(buf);
				} catch (IOException e) {
					throw new IllegalStateException(e);
				}
				mc.getNetworkHandler().onPlayerRespawn(packet);
				yaw = mc.player.yaw;
				pitch = mc.player.pitch;
			}
			if (event.serverFlags != null) {
				PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
				writeVarInt(buf, mc.player.getEntityId());
				buf.writeByte(0);
				buf.writeByte(event.serverFlags);
				buf.writeByte(0x7F);
				EntityTrackerUpdateS2CPacket packet = new EntityTrackerUpdateS2CPacket();
				try {
					packet.read(buf);
				} catch (IOException e) {
					throw new IllegalStateException(e);
				}
				mc.getNetworkHandler().onEntityTrackerUpdate(packet);
			}
			if (event.selfMove != null) {
				Scenario.SelfMove spec = event.selfMove;
				PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
				writeVarInt(buf, mc.player.getEntityId());
				Map<String, Object> before = positionBits(mc.player);
				try {
					if (spec.teleport != null) {
						buf.writeInt(spec.teleport[0]);
						buf.writeInt(spec.teleport[1]);
						buf.writeInt(spec.teleport[2]);
						buf.writeByte(spec.yaw);
						buf.writeByte(spec.pitch);
						buf.writeBoolean(spec.onGround);
						EntityPositionS2CPacket packet = new EntityPositionS2CPacket();
						packet.read(buf);
						packet.apply(mc.getNetworkHandler());
					} else {
						buf.writeByte(spec.delta[0]);
						buf.writeByte(spec.delta[1]);
						buf.writeByte(spec.delta[2]);
						buf.writeBoolean(spec.onGround);
						EntityS2CPacket.MoveRelative packet = new EntityS2CPacket.MoveRelative();
						packet.read(buf);
						packet.apply(mc.getNetworkHandler());
					}
				} catch (IOException e) {
					throw new IllegalStateException(e);
				}
				Map<String, Object> r = new LinkedHashMap<>();
				r.put("type", "self_move");
				r.put("player_before", before);
				r.put("player_after", positionBits(mc.player));
				received.add(r);
			}
			if (event.serverSpeed != null) {
				Scenario.ServerSpeed spec = event.serverSpeed;
				PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
				writeVarInt(buf, mc.player.getEntityId());
				buf.writeInt(1);
				byte[] key = "generic.movementSpeed".getBytes(StandardCharsets.UTF_8);
				writeVarInt(buf, key.length);
				buf.writeBytes(key);
				buf.writeDouble(spec.base);
				writeVarInt(buf, spec.modifiers.size());
				for (Scenario.Attribute mod : spec.modifiers) {
					UUID id = UUID.fromString(mod.uuid);
					buf.writeLong(id.getMostSignificantBits());
					buf.writeLong(id.getLeastSignificantBits());
					buf.writeDouble(mod.amount);
					buf.writeByte(mod.operation);
				}
				EntityAttributesS2CPacket packet = new EntityAttributesS2CPacket();
				try {
					packet.read(buf);
				} catch (IOException e) {
					throw new IllegalStateException(e);
				}
				mc.getNetworkHandler().onEntityAttributes(packet);
			}
			if (event.teleport != null) {
				Scenario.Teleport tp = event.teleport;
				PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
				buf.writeDouble(tp.x);
				buf.writeDouble(tp.y);
				buf.writeDouble(tp.z);
				buf.writeFloat(tp.yaw);
				buf.writeFloat(tp.pitch);
				buf.writeByte(tp.flags);
				PlayerPositionLookS2CPacket packet = new PlayerPositionLookS2CPacket();
				try {
					packet.read(buf);
				} catch (IOException e) {
					throw new IllegalStateException(e);
				}
				mc.getNetworkHandler().onPlayerPositionLook(packet);
				yaw = mc.player.yaw;
				pitch = mc.player.pitch;
				if (tp.syncServer) {
					double sx = mc.player.x;
					double sy = mc.player.y;
					double sz = mc.player.z;
					float syaw = mc.player.yaw;
					float spitch = mc.player.pitch;
					server.submit(() -> {
						ServerPlayerEntity player = serverPlayer(mc);
						player.refreshPositionAndAngles(sx, sy, sz, syaw, spitch);
					});
				}
			}
			if (event.serverTeleport != null) {
				Scenario.Teleport tp = event.serverTeleport;
				server.submit(() -> serverPlayer(mc).networkHandler.requestTeleport(
						tp.x, tp.y, tp.z, tp.yaw, tp.pitch));
			}
			if (event.serverSprint != null) {
				boolean sprinting = event.serverSprint;
				server.submit(() -> serverPlayer(mc).setSprinting(sprinting));
			}
		}
	}

	private static void writeVarInt(PacketByteBuf buf, int value) {
		while ((value & ~0x7F) != 0) {
			buf.writeByte((value & 0x7F) | 0x80);
			value >>>= 7;
		}
		buf.writeByte(value);
	}

	public void addedHitParticle(Particle particle) {
		if (receiving() && scenario.hitParticles
				&& "DamageParticle".equals(particle.getClass().getSimpleName())) {
			births.add(ParticleProbe.state(particle, true));
		}
	}

	private static final BlockPos CONTAINER_AT = new BlockPos(2, 4, 0);

	private void openWindow(IntegratedServer server, MinecraftClient mc, Scenario.Window window) {
		ServerPlayerEntity player = serverPlayer(mc);
		ServerWorld world = server.getWorld(0);
		if ("chest".equals(window.kind)) {
			SimpleInventory inventory = new SimpleInventory(window.title, true, window.rows * 9);
			for (Scenario.Stack spec : window.items) {
				inventory.setInvStack(spec.slot, stack(spec));
			}
			player.openInventory(inventory);
			return;
		}
		int id;
		switch (window.kind) {
			case "hopper": id = 154; break;
			case "dispenser": id = 23; break;
			case "dropper": id = 158; break;
			case "furnace": id = 61; break;
			case "brewing": id = 117; break;
			case "enchanting": id = 116; break;
			case "crafting": id = 58; break;
			case "anvil": id = 145; break;
			default: throw new IllegalStateException("unknown window kind " + window.kind);
		}
		world.setBlockState(CONTAINER_AT, Block.getById(id).getDefaultState());
		NamedScreenHandlerFactory factory;
		if ("crafting".equals(window.kind)) {
			factory = new CraftingTableBlock.ClientDummyScreenHandlerProvider(world, CONTAINER_AT);
		} else if ("anvil".equals(window.kind)) {
			factory = new AnvilBlock.AnvilNameableHandler(world, CONTAINER_AT);
		} else if ("enchanting".equals(window.kind)) {
			factory = (NamedScreenHandlerFactory) world.getBlockEntity(CONTAINER_AT);
		} else {
			player.openInventory((Inventory) world.getBlockEntity(CONTAINER_AT));
			fillOpenWindow(player, window);
			return;
		}
		player.openHandledScreen(factory);
		fillOpenWindow(player, window);
	}

	private static void fillOpenWindow(ServerPlayerEntity player, Scenario.Window window) {
		ScreenHandler handler = player.openScreenHandler;
		for (Scenario.Stack spec : window.items) {
			handler.getSlot(spec.slot).setStack(stack(spec));
		}
	}

	private static ItemStack stack(Scenario.Stack spec) {
		ItemStack stack = new ItemStack(Item.byRawId(spec.item), spec.count, spec.damage);
		for (int[] ench : spec.ench) {
			stack.addEnchantment(Enchantment.byRawId(ench[0]), ench[1]);
		}
		if (spec.canDestroy.length > 0) {
			NbtList blocks = new NbtList();
			for (String block : spec.canDestroy) {
				blocks.add(new NbtString(block));
			}
			stack.putSubNbt("CanDestroy", blocks);
		}
		if (spec.canPlaceOn.length > 0) {
			NbtList blocks = new NbtList();
			for (String block : spec.canPlaceOn) {
				blocks.add(new NbtString(block));
			}
			stack.putSubNbt("CanPlaceOn", blocks);
		}
		if (spec.name != null) {
			stack.setCustomName(spec.name);
		}
		return stack;
	}

	private boolean handMatches(MinecraftClient mc) {
		ItemStack held = mc.player.inventory.getMainHandStack();
		for (Scenario.Stack stack : scenario.hotbar) {
			if (stack.slot == mc.player.inventory.selectedSlot) {
				return held != null && Item.getRawId(held.getItem()) == stack.item;
			}
		}
		return held == null;
	}

	private void clearStrayItems(MinecraftClient mc) {
		IntegratedServer server = mc.getServer();
		Scenario target = scenario;
		log("held item does not match " + target.name + ", clearing again");
		server.submit(() -> {
			ServerWorld world = server.getWorld(0);
			for (Entity entity : new ArrayList<>(world.loadedEntities)) {
				if (entity instanceof ItemEntity) {
					entity.remove();
				}
			}
			ServerPlayerEntity player = server.getPlayerManager().getPlayers().get(0);
			player.inventory.clear();
			for (Scenario.Stack stack : target.hotbar) {
				player.inventory.setInvStack(stack.slot, stack(stack));
			}
			for (Scenario.Stack stack : target.armor) {
				player.inventory.armor[stack.slot] = stack(stack);
			}
			player.playerScreenHandler.sendContentUpdates();
		});
	}

	private void clearServerEntities(MinecraftClient mc) {
		IntegratedServer server = mc.getServer();
		server.submit(() -> {
			for (Entity entity : new ArrayList<>(server.getWorld(0).loadedEntities)) {
				if (!(entity instanceof PlayerEntity)) {
					entity.remove();
				}
			}
		});
	}

	private boolean stuck(String why) {
		if (waited == MAX_WAIT_TICKS) {
			log("setup is waiting for the client: " + why);
		}
		return false;
	}

	private boolean setupVisible(MinecraftClient mc) {
		ClientPlayerEntity player = mc.player;
		if (removeStrayClientEntities(mc)) {
			return stuck("a stray entity");
		}
		if (Math.abs(player.x - scenario.start.x) > 1.0E-9 || Math.abs(player.z - scenario.start.z) > 1.0E-9) {
			return stuck("the player is at " + player.x + "," + player.z);
		}
		for (Scenario.Stack stack : scenario.hotbar) {
			ItemStack seen = mc.player.inventory.getInvStack(stack.slot);
			if (seen == null || Item.getRawId(seen.getItem()) != stack.item || seen.count != stack.count) {
				return stuck("hotbar slot " + stack.slot + " holds " + seen);
			}
		}
		if (!handMatches(mc)) {
			if (waited % 20 == 19) {
				clearStrayItems(mc);
			}
			return stuck("the held item does not match");
		}
		for (Scenario.Stack stack : scenario.inventory) {
			ItemStack seen = mc.player.playerScreenHandler.getSlot(stack.slot).getStack();
			if (seen == null || Item.getRawId(seen.getItem()) != stack.item || seen.count != stack.count) {
				return false;
			}
		}
		for (Scenario.Stack stack : scenario.armor) {
			ItemStack seen = mc.player.inventory.armor[stack.slot];
			if (seen == null || Item.getRawId(seen.getItem()) != stack.item) {
				return false;
			}
		}
		for (Scenario.Effect effect : scenario.effects) {
			if (!mc.player.hasStatusEffect(effect.id)) {
				return false;
			}
		}
		for (Scenario.Box box : scenario.blocks) {
			if (box.id >= 8 && box.id <= 11) {
				continue;
			}
			Block block = Block.getById(box.id);
			if (scenario.loose) {
				continue;
			}
			if (!matches(mc.world.getBlockState(new BlockPos(box.from[0], box.from[1], box.from[2])), block, box.meta)
					|| !matches(mc.world.getBlockState(new BlockPos(box.to[0], box.to[1], box.to[2])), block, box.meta)) {
				if (waited == MAX_WAIT_TICKS) {
					BlockState seen = mc.world.getBlockState(new BlockPos(box.from[0], box.from[1], box.from[2]));
					log("setup block " + box.id + ":" + box.meta + " at " + Arrays.toString(box.from) + " is "
							+ Block.getIdByBlock(seen.getBlock()) + ":" + seen.getBlock().getData(seen));
				}
				return false;
			}
		}
		return true;
	}

	/** Places a sign with text through the server's own setblock command, as an operator would. */
	private void placeSign(IntegratedServer server, Scenario.SignText sign) {
		StringBuilder tag = new StringBuilder("{");
		for (int row = 0; row < 4; row++) {
			String line = row < sign.lines.length && sign.lines[row] != null ? sign.lines[row] : "";
			Map<String, String> component = new LinkedHashMap<>();
			component.put("text", line);
			String json = gson.toJson(component).replace("\\", "\\\\").replace("\"", "\\\"");
			tag.append(row == 0 ? "" : ",").append("Text").append(row + 1).append(":\"").append(json).append("\"");
		}
		tag.append("}");
		String name = sign.id == 63 ? "standing_sign" : "wall_sign";
		String command = "setblock " + sign.x + " " + sign.y + " " + sign.z + " " + name + " " + sign.meta + " replace " + tag;
		server.getCommandManager().execute(server, command);
		log("sign " + command);
	}

	private static boolean matches(BlockState state, Block block, int meta) {
		return state.getBlock() == block && block.getData(state) == meta;
	}

	private static void fill(ServerWorld world, Scenario.Box box, BlockState state) {
		for (int x = Math.min(box.from[0], box.to[0]); x <= Math.max(box.from[0], box.to[0]); x++) {
			for (int y = Math.min(box.from[1], box.to[1]); y <= Math.max(box.from[1], box.to[1]); y++) {
				for (int z = Math.min(box.from[2], box.to[2]); z <= Math.max(box.from[2], box.to[2]); z++) {
					world.setBlockState(new BlockPos(x, y, z), state);
				}
			}
		}
	}

	private void applyInput(MinecraftClient mc, Input input) {
		current = input;
		GameOptions o = mc.options;
		KeyBinding.setKeyPressed(o.forwardKey.getCode(), input.forward);
		KeyBinding.setKeyPressed(o.backKey.getCode(), input.back);
		KeyBinding.setKeyPressed(o.leftKey.getCode(), input.left);
		KeyBinding.setKeyPressed(o.rightKey.getCode(), input.right);
		KeyBinding.setKeyPressed(o.jumpKey.getCode(), input.jump);
		KeyBinding.setKeyPressed(o.sneakKey.getCode(), input.sneak);
		KeyBinding.setKeyPressed(o.sprintKey.getCode(), input.sprint);
		KeyBinding.setKeyPressed(o.attackKey.getCode(), input.attackHeld);
		KeyBinding.setKeyPressed(o.useKey.getCode(), input.useHeld);
		if (input.useClick) {
			KeyBinding.onKeyPressed(o.useKey.getCode());
		}
		if (input.slot != null) {
			mc.player.inventory.selectedSlot = input.slot;
		}
		if (input.click) {
			KeyBinding.onKeyPressed(o.attackKey.getCode());
		}
		if (input.pick) {
			KeyBinding.onKeyPressed(o.pickItemKey.getCode());
		}
		if (input.yaw != null) {
			yaw = input.yaw;
		}
		if (input.pitch != null) {
			pitch = input.pitch;
		}
		pinRotation(mc);
		if (input.velocity != null) {
			mc.player.velocityX = input.velocity[0];
			mc.player.velocityY = input.velocity[1];
			mc.player.velocityZ = input.velocity[2];
		}
	}

	private void spawnTargets(MinecraftClient mc) {
		for (int i = 0; i < scenario.entities.size(); i++) {
			Scenario.Target t = scenario.entities.get(i);
			Entity entity;
			boolean hanging = false;
			if ("pig".equals(t.type)) {
				entity = new PigEntity(mc.world);
			} else if ("mob".equals(t.type)) {
				entity = EntityType.createInstanceFromRawId(t.id, mc.world);
				if (t.elder && entity instanceof GuardianEntity) {
					((GuardianEntity) entity).setElder(true);
				}
				if (t.saddled && entity instanceof HorseBaseEntity) {
					((HorseBaseEntity) entity).setSaddled(true);
				}
			} else if ("object".equals(t.type)) {
				BlockPos cell = new BlockPos((int) Math.floor(t.x), (int) Math.floor(t.y), (int) Math.floor(t.z));
				if ("Painting".equals(t.name)) {
					entity = new PaintingEntity(mc.world, cell, Direction.getById(t.facing), t.motive);
					hanging = true;
				} else if ("ItemFrame".equals(t.name)) {
					entity = new ItemFrameEntity(mc.world, cell, Direction.getById(t.facing));
					hanging = true;
				} else if ("LeashKnot".equals(t.name)) {
					entity = new LeashKnotEntity(mc.world, cell);
					hanging = true;
				} else if ("FallingSand".equals(t.name)) {
					int[] block = t.block == null ? new int[] {12, 0} : t.block;
					entity = new FallingBlockEntity(mc.world, t.x, t.y, t.z, Block.getById(block[0]).stateFromData(block[1]));
				} else {
					entity = EntityType.createInstanceFromName(t.name, mc.world);
				}
			} else {
				entity = new OtherClientPlayerEntity(mc.world, new GameProfile(new UUID(0L, i + 1L), "target" + i));
			}
			if (entity == null) {
				throw new IllegalStateException("cannot create entity " + t.type + " " + t.id + " " + t.name);
			}
			if (!hanging) {
				entity.refreshPositionAndAngles(t.x, t.y, t.z, 0.0F, 0.0F);
			}
			mc.world.addEntity(FIRST_ENTITY_ID + i, entity);
			targets.add(entity);
		}
	}

	private List<Entity> flat() {
		List<Entity> list = new ArrayList<>();
		for (Entity entity : targets) {
			list.add(entity);
			if (entity instanceof EnderDragonEntity) {
				list.addAll(Arrays.asList(((EnderDragonEntity) entity).getParts()));
			}
		}
		return list;
	}

	private void spawnMount(MinecraftClient mc) {
		Scenario.Mount m = scenario.mount;
		if (m == null) {
			return;
		}
		Entity entity = "mob".equals(m.type) ? EntityType.createInstanceFromRawId(m.id, mc.world)
				: EntityType.createInstanceFromName(m.name, mc.world);
		if (entity == null) {
			throw new IllegalStateException("cannot create mount " + m.type + " " + m.id + " " + m.name);
		}
		entity.refreshPositionAndAngles(m.x, m.y, m.z, m.yaw, 0.0F);
		if (entity instanceof HorseBaseEntity && m.saddled) {
			((HorseBaseEntity) entity).setSaddled(true);
		}
		mc.world.addEntity(FIRST_ENTITY_ID + 50, entity);
		if (entity instanceof BoatEntity) {
			((BoatEntity) entity).method_3052(false);
		}
		mc.player.startRiding(entity);
		mounted = entity;
	}

	private void removeMount(MinecraftClient mc) {
		if (mounted != null) {
			mc.player.startRiding(null);
			mc.world.removeEntity(FIRST_ENTITY_ID + 50);
			mounted = null;
		}
	}

	private static Map<String, Object> vehicleState(Entity e) {
		Map<String, Object> v = new LinkedHashMap<>();
		v.put("x", bits(e.x));
		v.put("y", bits(e.y));
		v.put("z", bits(e.z));
		v.put("motion_x", bits(e.velocityX));
		v.put("motion_y", bits(e.velocityY));
		v.put("motion_z", bits(e.velocityZ));
		v.put("yaw", Integer.toHexString(Float.floatToRawIntBits(e.yaw)));
		v.put("pitch", Integer.toHexString(Float.floatToRawIntBits(e.pitch)));
		v.put("on_ground", e.onGround);
		return v;
	}

	private static boolean removeStrayClientEntities(MinecraftClient mc) {
		boolean removed = false;
		for (Entity entity : new ArrayList<>(mc.world.loadedEntities)) {
			if (!(entity instanceof PlayerEntity) && entity.getEntityId() < FIRST_ENTITY_ID) {
				mc.world.removeEntity(entity.getEntityId());
				removed = true;
			}
		}
		return removed;
	}

	private void removeTargets(MinecraftClient mc) {
		for (int i = 0; i < targets.size(); i++) {
			mc.world.removeEntity(FIRST_ENTITY_ID + i);
		}
		targets.clear();
	}

	private List<Map<String, Object>> targetBoxes() {
		List<Map<String, Object>> list = new ArrayList<>();
		for (Entity entity : flat()) {
			Box box = entity.getBoundingBox();
			Map<String, Object> e = new LinkedHashMap<>();
			e.put("box", Arrays.asList(bits(box.minX), bits(box.minY), bits(box.minZ),
					bits(box.maxX), bits(box.maxY), bits(box.maxZ)));
			e.put("margin", Integer.toHexString(Float.floatToRawIntBits(entity.getTargetingMargin())));
			e.put("player", entity instanceof OtherClientPlayerEntity);
			e.put("collidable", entity.collides());
			e.put("at", Arrays.asList(bits(entity.x), bits(entity.y), bits(entity.z)));
			list.add(e);
		}
		return list;
	}

	private Map<String, Object> target(BlockHitResult result) {
		Map<String, Object> t = new LinkedHashMap<>();
		if (result == null) {
			t.put("type", "NONE");
			return t;
		}
		t.put("type", result.type.name());
		if (result.entity != null) {
			t.put("entity", flat().indexOf(result.entity));
		}
		if (result.type == BlockHitResult.Type.BLOCK && result.getBlockPos() != null) {
			BlockPos block = result.getBlockPos();
			t.put("block", Arrays.asList(block.getX(), block.getY(), block.getZ()));
			t.put("face", result.direction.getId());
		}
		if (result.pos != null) {
			t.put("pos", Arrays.asList(bits(result.pos.x), bits(result.pos.y), bits(result.pos.z)));
		}
		return t;
	}

	private void pinRotation(MinecraftClient mc) {
		mc.player.yaw = yaw;
		mc.player.pitch = pitch;
		mc.player.prevYaw = yaw;
		mc.player.prevPitch = pitch;
	}

	private void releaseKeys(MinecraftClient mc) {
		if (current != null) {
			KeyBinding.releaseAllKeys();
			current = null;
		}
	}

	private boolean receiving() {
		return phase == Phase.RUN && Thread.currentThread() == tickThread;
	}

	public void receivedEntity(int id, Packet<?> packet) {
		if (!receiving() || !scenario.projectiles) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		if (packet instanceof EntitySpawnS2CPacket) {
			spawnedEntities.add(((EntitySpawnS2CPacket) packet).getId());
		}
		r.put("type", "entity");
		r.put("id", id);
		r.put("wire", packetWire(packet));
		received.add(r);
	}

	public void receivedWire(int id, Packet<?> packet) {
		if (!receiving() || !scenario.wire) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "wire");
		r.put("id", id);
		r.put("wire", packetWire(packet));
		received.add(r);
	}

	public void receivedAttach(Packet<?> packet) {
		int before = received.size();
		receivedWire(0x1B, packet);
		if (received.size() == before) {
			return;
		}
		MinecraftClient mc = MinecraftClient.getInstance();
		if (mc.player == null) {
			return;
		}
		attachRecord = received.get(before);
		attachRecord.put("player_before", positionBits(mc.player));
		Entity vehicle = mc.player.vehicle;
		if (vehicle != null) {
			Map<String, Object> v = positionBits(vehicle);
			v.put("min_y", bits(vehicle.getBoundingBox().minY));
			v.put("height", Integer.toHexString(Float.floatToRawIntBits(vehicle.height)));
			attachRecord.put("vehicle", v);
		}
	}

	public void afterAttach() {
		if (attachRecord == null) {
			return;
		}
		MinecraftClient mc = MinecraftClient.getInstance();
		if (mc.player != null) {
			attachRecord.put("player_after", positionBits(mc.player));
		}
		attachRecord = null;
	}

	private static Map<String, Object> positionBits(Entity e) {
		Map<String, Object> p = new LinkedHashMap<>();
		p.put("x", bits(e.x));
		p.put("y", bits(e.y));
		p.put("z", bits(e.z));
		return p;
	}

	public void afterTeleport() {
		if (!receiving()) {
			return;
		}
		MinecraftClient mc = MinecraftClient.getInstance();
		if (mc.player != null) {
			yaw = mc.player.yaw;
			pitch = mc.player.pitch;
		}
	}

	private List<Map<String, Object>> projectiles(MinecraftClient mc) {
		List<Map<String, Object>> out = new ArrayList<>();
		for (int id : spawnedEntities) {
			Entity entity = mc.world.getEntityById(id);
			if (entity == null) {
				continue;
			}
			Map<String, Object> e = new LinkedHashMap<>();
			e.put("id", entity.getEntityId());
			e.put("type", entity.getClass().getSimpleName());
			e.put("x", bits(entity.x));
			e.put("y", bits(entity.y));
			e.put("z", bits(entity.z));
			e.put("motion_x", bits(entity.velocityX));
			e.put("motion_y", bits(entity.velocityY));
			e.put("motion_z", bits(entity.velocityZ));
			e.put("yaw", Integer.toHexString(Float.floatToRawIntBits(entity.yaw)));
			e.put("pitch", Integer.toHexString(Float.floatToRawIntBits(entity.pitch)));
			if (entity instanceof FishingBobberEntity) {
				e.put("random", Long.toHexString(TapRandom.of(entity).state()));
			}
			out.add(e);
		}
		return out;
	}

	public void receivedSlot(ScreenHandlerSlotUpdateS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		ItemStack stack = packet.getItemStack();
		r.put("type", "slot");
		r.put("window", packet.getSyncId());
		r.put("slot", packet.getSlot());
		r.put("item", stack == null ? -1 : Item.getRawId(stack.getItem()));
		r.put("count", stack == null ? 0 : stack.count);
		r.put("damage", stack == null ? 0 : stack.getData());
		r.put("wire", stackWire(stack));
		received.add(r);
	}

	public void receivedItems(InventoryS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "window_items");
		r.put("window", packet.getScreenId());
		List<String> items = new ArrayList<>();
		for (ItemStack stack : packet.getSlotStacks()) {
			items.add(stackWire(stack));
		}
		r.put("items", items);
		received.add(r);
	}

	public void receivedOpen(OpenScreenS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "open_window");
		r.put("wire", packetWire(packet));
		r.put("window", packet.getId());
		r.put("kind", packet.getName());
		r.put("slots", packet.getSlotCount());
		received.add(r);
	}

	public void receivedClose(CloseScreenS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "close_window");
		r.put("wire", packetWire(packet));
		received.add(r);
	}

	public void receivedConfirm(ConfirmGuiActionS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "confirm");
		r.put("window", packet.getId());
		r.put("action", (int) packet.getActionId());
		r.put("accepted", packet.wasAccepted());
		received.add(r);
	}

	public void receivedProperty(ScreenHandlerPropertyUpdateS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "property");
		r.put("window", packet.getSyncId());
		r.put("property", packet.getPropertyId());
		r.put("value", packet.getValue());
		received.add(r);
	}

	public void soundPacket(boolean start) {
		if (receiving()) {
			inSoundPacket = start;
		}
	}

	public void soundPlayed(SoundInstance sound) {
		if (!receiving() || scenario == null || !scenario.sounds) {
			return;
		}
		Map<String, Object> s = new LinkedHashMap<>();
		s.put("name", sound.getIdentifier().getPath());
		s.put("volume", Integer.toHexString(Float.floatToRawIntBits(sound.getVolume())));
		s.put("pitch", Integer.toHexString(Float.floatToRawIntBits(sound.getPitch())));
		s.put("x", Integer.toHexString(Float.floatToRawIntBits(sound.getX())));
		s.put("y", Integer.toHexString(Float.floatToRawIntBits(sound.getY())));
		s.put("z", Integer.toHexString(Float.floatToRawIntBits(sound.getZ())));
		s.put("from_server", inSoundPacket);
		s.put("at_tick", tick);
		sounds.add(s);
	}

	public void receivedStatus(EntityStatusS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		MinecraftClient mc = MinecraftClient.getInstance();
		if (packet.getEntity(mc.world) != mc.player) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "status");
		r.put("status", (int) packet.getStatus());
		r.put("at_tick", tick);
		received.add(r);
	}

	public void receivedExplosion(ExplosionS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "explosion");
		r.put("x", Double.toHexString(packet.getX()));
		r.put("y", Double.toHexString(packet.getY()));
		r.put("z", Double.toHexString(packet.getZ()));
		r.put("radius", Integer.toHexString(Float.floatToRawIntBits(packet.getRadius())));
		r.put("at_tick", tick);
		received.add(r);
	}

	public void receivedVelocity(EntityVelocityUpdateS2CPacket packet) {
		if (receiving() && (scenario.fall || scenario.wire) && packet.getId() == MinecraftClient.getInstance().player.getEntityId()) {
			velocityUpdates.add(Arrays.asList(packet.getVelocityX(), packet.getVelocityY(), packet.getVelocityZ()));
		}
	}

	public void receivedChat(ChatMessageS2CPacket packet) {
		if (!receiving() || !(packet.getMessage() instanceof TranslatableText)) {
			return;
		}
		TranslatableText message = (TranslatableText) packet.getMessage();
		if (!"build.tooHigh".equals(message.getKey())) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "chat");
		r.put("key", message.getKey());
		r.put("args", message.getArgs());
		r.put("wire", packetWire(packet));
		received.add(r);
	}

	private void receivedBlock(BlockPos at, BlockState state) {
		Map<String, Object> r = new LinkedHashMap<>();
		Block block = state.getBlock();
		r.put("type", "block");
		r.put("pos", Arrays.asList(at.getX(), at.getY(), at.getZ()));
		r.put("state", Block.getIdByBlock(block) << 4 | block.getData(state));
		received.add(r);
	}

	public void receivedBlockUpdate(BlockUpdateS2CPacket packet) {
		if (receiving()) {
			receivedBlock(packet.getPos(), packet.getState());
		}
	}

	public void receivedChunkDelta(ChunkDeltaUpdateS2CPacket packet) {
		if (receiving()) {
			for (ChunkDeltaUpdateS2CPacket.ChunkDeltaRecord record : packet.getRecords()) {
				receivedBlock(record.getBlockPos(), record.getState());
			}
		}
	}

	public void receivedHealth(HealthUpdateS2CPacket packet) {
		if (!receiving()) {
			return;
		}
		Map<String, Object> r = new LinkedHashMap<>();
		r.put("type", "health");
		r.put("food", packet.getFood());
		r.put("at_tick", tick);
		received.add(r);
	}

	public void sentOnConnection(Packet<?> packet) {
		if (!capturing) {
			return;
		}
		if (packet == lastSent) {
			lastSent = null;
			return;
		}
		if (packet instanceof ConfirmGuiActionC2SPacket) {
			Map<String, Object> p = new LinkedHashMap<>();
			p.put("type", "confirm");
			p.put("wire", packetWire(packet));
			packets.add(p);
			return;
		}
		if (packet instanceof PlayerMoveC2SPacket) {
			recordSent(packet);
		}
	}

	public void sent(Packet<?> packet) {
		if (!capturing) {
			return;
		}
		lastSent = packet;
		recordSent(packet);
	}

	private void recordSent(Packet<?> packet) {
		Map<String, Object> p = new LinkedHashMap<>();
		if (packet instanceof PlayerMoveC2SPacket) {
			PlayerMoveC2SPacket move = (PlayerMoveC2SPacket) packet;
			boolean position = move.isPositionChanged();
			boolean look = move.isLookChanged();
			p.put("type", position && look ? "position_look" : position ? "position" : look ? "look" : "ground");
			if (position) {
				p.put("x", bits(move.getX()));
				p.put("y", bits(move.getY()));
				p.put("z", bits(move.getZ()));
			}
			if (look) {
				p.put("yaw", Integer.toHexString(Float.floatToRawIntBits(move.getYaw())));
				p.put("pitch", Integer.toHexString(Float.floatToRawIntBits(move.getPitch())));
			}
			p.put("on_ground", move.isOnGround());
		} else if (packet instanceof ClientCommandC2SPacket) {
			p.put("type", "action");
			ClientCommandC2SPacket command = (ClientCommandC2SPacket) packet;
			p.put("action", command.getMode().name());
			if (command.getMode() == ClientCommandC2SPacket.Mode.RIDING_JUMP) {
				p.put("jump", command.getMountJumpHeight());
			}
		} else if (packet instanceof PlayerActionC2SPacket) {
			PlayerActionC2SPacket action = (PlayerActionC2SPacket) packet;
			p.put("type", "dig");
			p.put("action", action.getAction().name());
			BlockPos pos = action.getPos();
			p.put("pos", Arrays.asList(pos.getX(), pos.getY(), pos.getZ()));
			p.put("face", action.getDirection().getId());
		} else if (packet instanceof PlayerInteractBlockC2SPacket) {
			PlayerInteractBlockC2SPacket use = (PlayerInteractBlockC2SPacket) packet;
			p.put("type", "use_item");
			BlockPos at = use.getPos();
			p.put("pos", Arrays.asList(at.getX(), at.getY(), at.getZ()));
			p.put("face", use.getDirectionId());
			p.put("wire", packetWire(use));
		} else if (packet instanceof ClickWindowC2SPacket) {
			ClickWindowC2SPacket click = (ClickWindowC2SPacket) packet;
			p.put("type", "click_window");
			p.put("window", click.getSyncId());
			p.put("slot", click.getSlot());
			p.put("button", click.getButton());
			p.put("mode", click.getActionType());
			p.put("action", (int) click.getTransactionId());
			p.put("wire", packetWire(click));
		} else if (packet instanceof CreativeInventoryActionC2SPacket) {
			p.put("type", "creative_action");
			p.put("slot", ((CreativeInventoryActionC2SPacket) packet).getSlot());
			p.put("wire", packetWire(packet));
		} else if (packet instanceof GuiCloseC2SPacket) {
			p.put("type", "close_window");
			p.put("wire", packetWire(packet));
		} else if (packet instanceof ClientStatusC2SPacket) {
			p.put("type", "client_status");
			p.put("mode", ((ClientStatusC2SPacket) packet).getMode().name());
			p.put("wire", packetWire(packet));
		} else if (packet instanceof UpdateSelectedSlotC2SPacket) {
			p.put("type", "held_item");
			p.put("slot", ((UpdateSelectedSlotC2SPacket) packet).getSelectedSlot());
		} else if (packet instanceof UpdatePlayerAbilitiesC2SPacket) {
			p.put("type", "abilities");
			p.put("wire", packetWire(packet));
		} else if (packet instanceof PlayerInputC2SPacket) {
			p.put("type", "steer");
			p.put("wire", packetWire(packet));
		} else if (packet instanceof HandSwingC2SPacket) {
			p.put("type", "swing");
		} else if (packet instanceof PlayerInteractEntityC2SPacket) {
			PlayerInteractEntityC2SPacket use = (PlayerInteractEntityC2SPacket) packet;
			p.put("type", "use_entity");
			p.put("action", use.getType().name());
			p.put("entity", flat().indexOf(use.getEntity(MinecraftClient.getInstance().world)));
			if (use.getType() == PlayerInteractEntityC2SPacket.Type.INTERACT_AT) {
				p.put("hit", Arrays.asList(
						Integer.toHexString(Float.floatToRawIntBits((float) use.getHitPosition().x)),
						Integer.toHexString(Float.floatToRawIntBits((float) use.getHitPosition().y)),
						Integer.toHexString(Float.floatToRawIntBits((float) use.getHitPosition().z))));
			}
		} else {
			return;
		}
		packets.add(p);
	}

	private static final String SPRINT_MODIFIER = "662a6b8d-da3e-4c1c-8813-96ea6097278d";

	private static List<Map<String, Object>> effectsState(ClientPlayerEntity p) {
		List<Map<String, Object>> out = new ArrayList<>();
		for (StatusEffectInstance effect : p.getStatusEffectInstances()) {
			Map<String, Object> e = new LinkedHashMap<>();
			e.put("id", effect.getEffectId());
			e.put("amplifier", effect.getAmplifier());
			e.put("duration", effect.getDuration());
			out.add(e);
		}
		return out;
	}

	private static Map<String, Object> attributesState(ClientPlayerEntity p, boolean sprint) {
		Map<String, Object> out = new LinkedHashMap<>();
		for (EntityAttribute attribute : new EntityAttribute[] {EntityAttributes.GENERIC_MOVEMENT_SPEED,
				EntityAttributes.GENERIC_MAX_HEALTH}) {
			EntityAttributeInstance instance = p.getAttributeContainer().get(attribute);
			Map<String, Object> a = new LinkedHashMap<>();
			a.put("base", bits(instance.getBaseValue()));
			a.put("value", bits(instance.getValue()));
			List<Map<String, Object>> modifiers = new ArrayList<>();
			for (AttributeModifier modifier : instance.getModifiers()) {
				if (!sprint && SPRINT_MODIFIER.equals(modifier.getId().toString())) {
					continue;
				}
				Map<String, Object> m = new LinkedHashMap<>();
				m.put("uuid", modifier.getId().toString());
				m.put("amount", bits(modifier.getAmount()));
				m.put("operation", modifier.getOperation());
				modifiers.add(m);
			}
			a.put("modifiers", modifiers);
			out.put(attribute == EntityAttributes.GENERIC_MAX_HEALTH ? "max_health" : "movement_speed", a);
		}
		out.put("max_health_float", Integer.toHexString(Float.floatToRawIntBits(p.getMaxHealth())));
		return out;
	}

	private static Map<String, Object> abilitiesState(ClientPlayerEntity p) {
		Map<String, Object> a = new LinkedHashMap<>();
		a.put("flying", p.abilities.flying);
		a.put("allow_flying", p.abilities.allowFlying);
		a.put("invulnerable", p.abilities.invulnerable);
		a.put("creative_mode", p.abilities.creativeMode);
		a.put("fly_speed", Integer.toHexString(Float.floatToRawIntBits(p.abilities.getFlySpeed())));
		a.put("walk_speed", Integer.toHexString(Float.floatToRawIntBits(p.abilities.getWalkSpeed())));
		return a;
	}

	private static Map<String, Object> snapshot(ClientPlayerEntity p, int tick, boolean fall) {
		Map<String, Object> s = new LinkedHashMap<>();
		s.put("tick", tick);
		s.put("x", bits(p.x));
		s.put("y", bits(p.y));
		s.put("z", bits(p.z));
		s.put("motion_x", bits(p.velocityX));
		s.put("motion_y", bits(p.velocityY));
		s.put("motion_z", bits(p.velocityZ));
		s.put("yaw", Integer.toHexString(Float.floatToRawIntBits(p.yaw)));
		s.put("pitch", Integer.toHexString(Float.floatToRawIntBits(p.pitch)));
		s.put("on_ground", p.onGround);
		s.put("sprinting", p.isSprinting());
		s.put("sneaking", p.isSneaking());
		s.put("collided_horizontally", p.horizontalCollision);
		s.put("health", p.getHealth());
		if (fall) {
			s.put("fall_distance", Integer.toHexString(Float.floatToRawIntBits(p.fallDistance)));
		}
		return s;
	}

	private static String bits(double value) {
		return Long.toHexString(Double.doubleToRawLongBits(value));
	}

	private void write() {
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("scenario", scenario.name);
		out.put("version", "1.8.9");
		out.put("ticks", trace);
		File file = new File(outDir, scenario.name + ".json");
		try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(out, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + file, e);
		}
		log("wrote " + file);
	}

	private void fail(MinecraftClient mc, String reason) {
		log("FAILED " + scenario.name + ": " + reason);
		phase = Phase.DONE;
		mc.scheduleStop();
	}

	private static ServerPlayerEntity serverPlayer(MinecraftClient mc) {
		IntegratedServer server = mc.getServer();
		if (server == null || server.getPlayerManager() == null) {
			return null;
		}
		List<ServerPlayerEntity> players = server.getPlayerManager().getPlayers();
		return players.isEmpty() ? null : players.get(0);
	}

	private static void deleteTree(File file) {
		File[] children = file.listFiles();
		if (children != null) {
			for (File child : children) {
				deleteTree(child);
			}
		}
		file.delete();
	}

	private static void log(String message) {
		System.out.println("[mako-oracle] " + message);
	}
}
