package eu.makoclient.oracle;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.mojang.authlib.GameProfile;
import eu.makoclient.oracle.mixin.GameRendererAccessor;
import eu.makoclient.oracle.mixin.ItemInHandRendererAccessor;
import eu.makoclient.oracle.mixin.LocalPlayerAccessor;
import eu.makoclient.oracle.mixin.MinecraftAccessor;
import eu.makoclient.oracle.mixin.MultiPlayerGameModeAccessor;
import io.netty.buffer.Unpooled;
import java.io.File;
import java.io.IOException;
import java.io.Reader;
import java.io.Writer;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.CopyOnWriteArrayList;
import net.minecraft.client.Camera;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Options;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.screens.ChatScreen;
import net.minecraft.client.gui.screens.inventory.AbstractSignEditScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.input.MouseButtonInfo;
import net.minecraft.network.chat.Component;
import net.minecraft.world.MenuProvider;
import net.minecraft.world.SimpleContainer;
import net.minecraft.world.SimpleMenuProvider;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.AnvilMenu;
import net.minecraft.world.inventory.BlastFurnaceMenu;
import net.minecraft.world.inventory.BrewingStandMenu;
import net.minecraft.world.inventory.ContainerData;
import net.minecraft.world.inventory.DataSlot;
import net.minecraft.world.inventory.SmokerMenu;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.CraftingMenu;
import net.minecraft.world.inventory.DispenserMenu;
import net.minecraft.world.inventory.EnchantmentMenu;
import net.minecraft.world.inventory.FurnaceMenu;
import net.minecraft.world.inventory.HopperMenu;
import net.minecraft.world.inventory.LecternMenu;
import net.minecraft.world.inventory.LoomMenu;
import net.minecraft.world.inventory.MenuType;
import net.minecraft.world.inventory.SmithingMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.player.RemotePlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponents;
import net.minecraft.util.Unit;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.protocol.game.ClientboundSetExperiencePacket;
import net.minecraft.network.protocol.game.ClientboundTrackedWaypointPacket;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket;
import net.minecraft.network.protocol.game.ClientboundSetHeldSlotPacket;
import net.minecraft.network.protocol.game.ServerboundClientCommandPacket;
import net.minecraft.network.protocol.game.ServerboundContainerClickPacket;
import net.minecraft.network.protocol.game.ServerboundContainerButtonClickPacket;
import net.minecraft.network.protocol.game.ServerboundContainerClosePacket;
import net.minecraft.network.protocol.game.ServerboundSelectBundleItemPacket;
import net.minecraft.network.protocol.game.ServerboundSelectTradePacket;
import net.minecraft.network.protocol.game.ServerboundInteractPacket;
import net.minecraft.network.protocol.game.ServerboundMovePlayerPacket;
import net.minecraft.network.protocol.game.ServerboundMoveVehiclePacket;
import net.minecraft.network.protocol.game.ServerboundPaddleBoatPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerAbilitiesPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerActionPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerCommandPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerInputPacket;
import net.minecraft.network.protocol.game.ServerboundSetCarriedItemPacket;
import net.minecraft.network.protocol.game.ServerboundSetCreativeModeSlotPacket;
import net.minecraft.network.protocol.game.ServerboundSwingPacket;
import net.minecraft.network.protocol.game.ServerboundUseItemOnPacket;
import net.minecraft.network.protocol.game.ServerboundUseItemPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.client.server.IntegratedServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.Difficulty;
import net.minecraft.world.effect.MobEffect;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Mob;
import net.minecraft.world.entity.Pose;
import net.minecraft.world.entity.ai.attributes.Attribute;
import net.minecraft.world.entity.ai.attributes.AttributeInstance;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.entity.player.Abilities;
import net.minecraft.world.flag.FeatureFlags;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.TooltipFlag;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.enchantment.Enchantment;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelSettings;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.Property;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.level.dimension.BuiltinDimensionTypes;
import net.minecraft.world.level.dimension.LevelStem;
import net.minecraft.world.level.levelgen.WorldDimensions;
import net.minecraft.world.level.gamerules.GameRules;
import net.minecraft.world.level.levelgen.FlatLevelSource;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.levelgen.presets.WorldPresets;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.biome.FixedBiomeSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.flat.FlatLevelGeneratorPreset;
import net.minecraft.world.level.levelgen.flat.FlatLevelGeneratorPresets;
import net.minecraft.world.level.levelgen.flat.FlatLevelGeneratorSettings;
import net.minecraft.world.level.WorldDataConfiguration;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

public final class Oracle {
	private static final Oracle INSTANCE = new Oracle();
	private static final String WORLD = "mako-oracle";
	private static final int MAX_WAIT_TICKS = 400;
	private static final int FIRST_ENTITY_ID = 90000;

	/** The player changed dimension for the scenario being set up: its fall distance starts again. */
	private boolean hopped;

	private enum Phase { BOOT, WAIT_WORLD, SETUP, HOP, WAIT_SETUP, SETTLE, RUN, DONE }

	private final Gson gson = new GsonBuilder().disableHtmlEscaping().create();
	private final List<File> scenarioFiles = new ArrayList<>();
	private final File outDir;
	private final boolean enabled;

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
	/** The mouse turned the player: leave the rotation alone until a step sets one. */
	private boolean freeLook;
	private float pitch;
	private List<Map<String, Object>> packets = new ArrayList<>();
	private boolean capturing;
	private int frames;
	private long runStart;
	private long tickStart;
	private final List<Entity> targets = new ArrayList<>();
	private Entity mounted;
	private GameType modeNow = GameType.SURVIVAL;
	private boolean abilitiesTouched;
	private final List<Object[]> modifiersAdded = new ArrayList<>();
	private ItemStack lastHeld;
	private final List<Entity> serverMobs = new CopyOnWriteArrayList<>();
	private Entity serverVehicle;
	private Vec3 motionAfterPacket;
	/** The motion the player had when the tick began, before this tick's packets and input. */
	private Vec3 motionHead;
	private int interactionSequence;
	private final boolean shots = Boolean.getBoolean("mako.oracle.shots");
	/**
	 * Shots asked for whose file has not been collected yet, by name. Each one is grabbed into its own
	 * game directory: the game names files after the millisecond and an asynchronous save does not see
	 * a file of the same name that is still being written, so shots of 1 tick steps (a few ms apart)
	 * overwrote each other and only a handful of 24 survived.
	 */
	private final LinkedHashMap<String, File> pendingShots = new LinkedHashMap<>();
	private int shotCounter;
	private final List<String> lateShots = new ArrayList<>();
	private int shotWait;

	public static Oracle get() {
		return INSTANCE;
	}

	private Oracle() {
		String scenarios = System.getProperty("mako.oracle.scenarios");
		String out = System.getProperty("mako.oracle.out");
		enabled = scenarios != null && out != null && !PackSession.active();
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

	/**
	 * A folder {@code datapack/<name>} next to the scenario files is copied into the world's datapacks folder, found
	 * with /reload and turned on with /datapack enable, so the real server sends that pack's advancement tree (or
	 * whatever else the pack holds). Returns true once the pack is active (at once when there is none).
	 */
	private boolean datapackReady(Minecraft mc) {
		if (datapackStage == 3) {
			return true;
		}
		java.nio.file.Path src = java.nio.file.Path.of(System.getProperty("mako.oracle.scenarios", "."), "datapack");
		if (!Files.isDirectory(src)) {
			datapackStage = 3;
			return true;
		}
		IntegratedServer server = mc.getSingleplayerServer();
		datapackTicks++;
		try {
			if (datapackStage == 0) {
				java.nio.file.Path dst = mc.gameDirectory.toPath().resolve("saves").resolve(WORLD).resolve("datapacks");
				try (java.util.stream.Stream<java.nio.file.Path> walk = Files.walk(src)) {
					for (java.nio.file.Path from : (Iterable<java.nio.file.Path>) walk::iterator) {
						java.nio.file.Path to = dst.resolve(src.relativize(from).toString());
						if (Files.isDirectory(from)) {
							Files.createDirectories(to);
						} else {
							Files.copy(from, to, java.nio.file.StandardCopyOption.REPLACE_EXISTING);
						}
					}
				}
				server.execute(() -> server.getCommands().performPrefixedCommand(server.createCommandSourceStack(), "reload"));
				datapackStage = 1;
				datapackTicks = 0;
			} else if (datapackStage == 1 && datapackTicks > 100) {
				try (java.util.stream.Stream<java.nio.file.Path> list = Files.list(src)) {
					for (java.nio.file.Path pack : (Iterable<java.nio.file.Path>) list::iterator) {
						String name = pack.getFileName().toString();
						server.execute(() -> server.getCommands().performPrefixedCommand(server.createCommandSourceStack(),
								"datapack enable \"file/" + name + "\""));
					}
				}
				datapackStage = 2;
				datapackTicks = 0;
			} else if (datapackStage == 2 && datapackTicks > 100) {
				log("datapack installed");
				datapackStage = 3;
				return true;
			}
		} catch (java.io.IOException e) {
			throw new IllegalStateException("datapack install failed", e);
		}
		return false;
	}

	private int datapackStage;
	private int datapackTicks;

	public void beforeTick(Minecraft mc) {
		if (PackSession.active()) {
			PackSession.tick(mc);
			return;
		}
		if (!enabled) {
			return;
		}
		switch (phase) {
			case BOOT:
				boot(mc);
				break;
			case WAIT_WORLD:
				if (mc.player != null && mc.level != null && serverPlayer(mc) != null && datapackReady(mc)) {
					IntegratedServer server = mc.getSingleplayerServer();
					server.execute(() -> {
						ServerLevel overworld = server.overworld();
						overworld.getGameRules().set(GameRules.SPAWN_MOBS, false, server);
						overworld.getGameRules().set(GameRules.ADVANCE_TIME, false, server);
						overworld.setDayTime(6000L);
						if (shots) {
							server.getCommands().performPrefixedCommand(server.createCommandSourceStack(), "gamerule advance_weather false");
							server.getCommands().performPrefixedCommand(server.createCommandSourceStack(), "weather clear 1000000");
							for (String rule : new String[] {"send_command_feedback", "show_advancement_messages",
									"log_admin_commands", "command_block_output"}) {
								server.getCommands().performPrefixedCommand(server.createCommandSourceStack(),
										"gamerule " + rule + " false");
							}
						}
					});
					next(mc);
				}
				break;
			case SETUP:
				setup(mc);
				break;
			case SETTLE:
				pinRotation(mc);
				break;
			case RUN:
				if (tick >= scenario.totalTicks()) {
					releaseKeys(mc);
					break;
				}
				Capture.tick(tick);
				if (scenario.attrs && mc.player != null) {
					motionHead = mc.player.getDeltaMovement();
				}
				runEvents(mc);
				FakePlayer.tick(mc.getSingleplayerServer());
				applyInput(mc, scenario.inputAt(tick));
				capturing = true;
				tickStart = System.nanoTime();
				stall();
				break;
			default:
				releaseKeys(mc);
				break;
		}
	}

	public void afterTick(Minecraft mc) {
		if (!enabled) {
			return;
		}
		collectShot(mc);
		if (shots && (scenario == null || !scenario.toasts)) {
			// Advancement, recipe and tutorial toasts would sit on top of the HUD in every frame.
			mc.getToastManager().clear();
		}
		if (shots) {
			mc.options.bobView().set(scenario != null && scenario.bobView);
			int[] size = scenario != null && scenario.window != null ? scenario.window : new int[] {854, 480};
			if (mc.getWindow().getScreenWidth() != size[0] || mc.getWindow().getScreenHeight() != size[1]) {
				mc.getWindow().setWindowed(size[0], size[1]);
			}
		}
		mc.options.fovEffectScale().set(scenario != null && scenario.fovEffects != null ? scenario.fovEffects : 1.0);
		mc.options.glintSpeed().set(scenario != null && scenario.glintSpeed != null ? scenario.glintSpeed : 0.5);
		switch (phase) {
			case HOP:
				if (++waited > MAX_WAIT_TICKS) {
					fail(mc, "the dimension change did not reach the client");
				} else if (mc.level != null && mc.player != null && mc.screen == null && waited > 5
						&& mc.level.dimension().equals(dimensionOf(scenario))) {
					setup(mc);
				}
				break;
			case WAIT_SETUP:
				clearServerEntities(mc);
				if (++waited > MAX_WAIT_TICKS) {
					fail(mc, "scenario setup did not reach the client");
				} else if (setupVisible(mc)) {
					phase = Phase.SETTLE;
					settled = 0;
					freeLook = false;
					mousePrimed = false;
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
					if (shots) {
						// Setup chatter (gamerule and weather feedback) is not part of any scenario's picture.
						mc.gui.getChat().clearMessages(true);
					}
					trace = new ArrayList<>();
					Map<String, Object> initial = snapshot(mc.player, -1);
					AABB bounds = mc.player.getBoundingBox();
					initial.put("bounds", Arrays.asList(bits(bounds.minX), bits(bounds.minY), bits(bounds.minZ),
							bits(bounds.maxX), bits(bounds.maxY), bits(bounds.maxZ)));
					LocalPlayerAccessor sent = (LocalPlayerAccessor) mc.player;
					Map<String, Object> last = new LinkedHashMap<>();
					last.put("x", bits(sent.makoLastX()));
					last.put("y", bits(sent.makoLastY()));
					last.put("z", bits(sent.makoLastZ()));
					last.put("yaw", Integer.toHexString(Float.floatToRawIntBits(sent.makoLastYaw())));
					last.put("pitch", Integer.toHexString(Float.floatToRawIntBits(sent.makoLastPitch())));
					last.put("ticks_since_position", sent.makoTicksSincePosition());
					last.put("sprinting", sent.makoLastSprinting());
					last.put("sneaking", sent.makoLastSneaking());
					last.put("on_ground", sent.makoLastOnGround());
					last.put("horizontal_collision", sent.makoLastHorizontalCollision());
					last.put("input", inputBits(sent.makoLastInput()));
					initial.put("last_sent", last);
					initial.put("entity_id", mc.player.getId());
					if (mc.player.getVehicle() != null) {
						initial.put("vehicle", riddenState(mc.player.getVehicle()));
					}
					initial.put("effects", effectsState(mc.player));
					initial.put("attributes", attributesState(mc.player, false));
					initial.put("abilities", abilitiesState(mc.player));
					initial.put("interaction_sequence", interactionSequence);
					trace.add(initial);
					lastHeld = mc.player.getInventory().getSelectedItem();
					tick = 0;
					packets = new ArrayList<>();
					runStart = System.nanoTime();
					capturing = true;
					Capture.recordSounds(true);
					ModelRecorder.start(scenario.recordModel);
					phase = Phase.RUN;
				}
				break;
			case RUN:
				if (tick >= scenario.totalTicks()) {
					// Every tick is recorded; the last screenshot may still be on its way to disk.
					if (pendingShots.isEmpty() && lateShots.isEmpty()) {
						finishScenario(mc);
					} else if (++shotWait > 200) {
						fail(mc, "screenshot " + pendingShots.keySet().iterator().next() + " was not saved");
					}
					break;
				}
				if (!mc.player.isAlive() && scenario.events.stream().noneMatch(e -> e.respawn)) {
					fail(mc, "player died");
					break;
				}
				capturing = false;
				Map<String, Object> state = snapshot(mc.player, tick);
				state.put("packets", packets);
				if (scenario.frameTimes) {
					state.put("frame", frames);
					state.put("millis", (tickStart - runStart) / 1_000_000L);
					putFrameView(mc, state);
				}
				if (scenario.fovTrace || scenario.shotAfterFrame) {
					state.put("fov_modifier", floatField(mc.gameRenderer, "fovModifier"));
				}
				List<Map<String, Object>> played = Capture.drainSounds();
				if (!played.isEmpty()) {
					state.put("sounds", played);
				}
				if (mc.screen instanceof AbstractSignEditScreen) {
					state.put("sign_editor", true);
				}
				if (scenario.combat) {
					combatState(mc, state);
				}
				if (scenario.probe.length > 0) {
					List<String> probed = new ArrayList<>();
					for (int[] at : scenario.probe) {
						probed.add(stateId(mc.level.getBlockState(new BlockPos(at[0], at[1], at[2]))));
					}
					state.put("probe", probed);
				}
				if (scenario.usesItems()) {
					ItemStack stack = mc.player.getInventory().getSelectedItem();
					Map<String, Object> held = new LinkedHashMap<>();
					held.put("item", stack.isEmpty() ? null : itemId(stack.getItem()));
					held.put("count", stack.isEmpty() ? 0 : stack.getCount());
					state.put("held", held);
					state.put("using", mc.player.isUsingItem());
					state.put("use_ticks", mc.player.getTicksUsingItem());
					state.put("food", mc.player.getFoodData().getFoodLevel());
				}
				if (mc.player.getVehicle() != null) {
					state.put("vehicle", riddenState(mc.player.getVehicle()));
					state.put("jump_scale", Integer.toHexString(Float.floatToRawIntBits(mc.player.getJumpRidingScale())));
				}
				if (mounted != null && mc.player.getVehicle() != mounted) {
					state.put("left_vehicle", vehicleState(mounted));
				}
				if (serverVehicle != null) {
					Entity seen = mc.level.getEntity(serverVehicle.getId());
					if (seen != null) {
						Map<String, Object> extra = vehicleState(seen);
						extra.put("id", seen.getId());
						extra.put("fall_distance", bits(seen.fallDistance));
						extra.put("riding", mc.player.getVehicle() == seen);
						String status = fieldText(seen, "status");
						if (status != null) {
							extra.put("status", status);
						}
						String old = fieldText(seen, "oldStatus");
						if (old != null) {
							extra.put("old_status", old);
						}
						state.put("client_vehicle", extra);
					}
				}
				if (scenario.recordTargets) {
					List<Map<String, Object>> states = new ArrayList<>();
					for (Entity target : targets) {
						states.add(vehicleState(target));
					}
					state.put("targets", states);
				}
				if (scenario.projectiles) {
					List<Map<String, Object>> flying = new ArrayList<>();
					for (Entity e : mc.level.entitiesForRendering()) {
						String type = BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).toString();
						if (type.equals("minecraft:trident") || type.equals("minecraft:arrow")
								|| type.equals("minecraft:spectral_arrow") || type.equals("minecraft:snowball")
								|| type.equals("minecraft:egg") || type.equals("minecraft:ender_pearl")
								|| type.equals("minecraft:splash_potion") || type.equals("minecraft:lingering_potion")
								|| type.equals("minecraft:experience_bottle") || type.equals("minecraft:fishing_bobber")) {
							Map<String, Object> entry = riddenState(e);
							if (e instanceof net.minecraft.world.entity.projectile.arrow.AbstractArrow arrow) {
								entry.put("ground_time", groundTime(arrow));
							}
							flying.add(entry);
						}
					}
					state.put("projectiles", flying);
					Map<String, Object> mine = new LinkedHashMap<>();
					mine.put("swinging", mc.player.swinging);
					mine.put("swing_time", mc.player.swingTime);
					mine.put("arm", mc.player.swingingArm == null ? null : mc.player.swingingArm.name());
					mine.put("anim", floatBits(mc.player.attackAnim));
					mine.put("anim_o", floatBits(mc.player.oAttackAnim));
					state.put("own_swing", mine);
				}
				if (scenario.music) {
					state.put("music", Capture.musicState(mc.getMusicManager()));
				}
				if (scenario.recordParticles) {
					state.put("particles", recordParticles(mc));
				}
				if (scenario.recordModel) {
					state.put("models", ModelRecorder.take());
					state.put("submitted", ModelRecorder.takeSubmitted());
					state.put("glint", ModelRecorder.glint(mc.options.glintSpeed().get()));
				}
				if (scenario.recordHand) {
					state.put("hand", HandRecorder.take());
				}
				if (scenario.hasUi()) {
					state.put("ui", uiState(mc));
				}
				if (!scenario.events.isEmpty()) {
					ItemStack held = mc.player.getInventory().getSelectedItem();
					state.put("selected", mc.player.getInventory().getSelectedSlot());
					state.put("stack_changed", held != lastHeld);
					lastHeld = held;
				}
				if (scenario.spectatorState) {
					Map<String, Object> own = new LinkedHashMap<>();
					own.put("fly_speed", floatBits(mc.player.getAbilities().getFlyingSpeed()));
					own.put("walk_speed", floatBits(mc.player.getAbilities().getWalkingSpeed()));
					own.put("flying", mc.player.getAbilities().flying);
					own.put("may_fly", mc.player.getAbilities().mayfly);
					own.put("camera", mc.getCameraEntity() == null ? -1 : mc.getCameraEntity().getId());
					own.put("self", mc.player.getId());
					own.put("screen", mc.screen == null ? "" : mc.screen.getClass().getSimpleName());
					own.put("grabbed", mc.mouseHandler.isMouseGrabbed());
					own.put("selected", mc.player.getInventory().getSelectedSlot());
					state.put("spectator", own);
				}
				if (scenario.allPackets) {
					// The loading and death screens are screens of their own: the tick they close is data.
					state.put("screen", mc.screen == null ? "" : mc.screen.getClass().getSimpleName());
				}
				trace.add(state);
				tick++;
				packets = new ArrayList<>();
				capturing = tick < scenario.totalTicks();
				if (shots) {
					String shot = scenario.screenshotAt(tick - 1);
					if (shot != null) {
						if (scenario.shotAfterFrame) {
							lateShots.add(scenario.name + "-" + shot);
						} else {
							takeShot(mc, scenario.name + "-" + shot);
						}
					}
				}
				if (tick >= scenario.totalTicks() && pendingShots.isEmpty()) {
					finishScenario(mc);
				} else if (tick >= scenario.totalTicks()) {
					shotWait = 0;
				}
				break;
			default:
				break;
		}
	}

	/** Options this scenario changed, with the value to put back. */
	private final Map<String, Object> savedOptions = new LinkedHashMap<>();
	private final java.util.List<net.minecraft.world.entity.player.PlayerModelPart> hiddenParts = new ArrayList<>();
	private String savedLanguage;

	private final Map<net.minecraft.client.KeyMapping, String> savedBinds = new LinkedHashMap<>();

	private void bind(net.minecraft.client.KeyMapping mapping, String input) {
		mapping.setKey(com.mojang.blaze3d.platform.InputConstants.getKey(input));
	}

	private void applyBinds(Minecraft mc, Scenario target) {
		for (Map.Entry<String, String> entry : target.binds.entrySet()) {
			net.minecraft.client.KeyMapping found = null;
			for (net.minecraft.client.KeyMapping mapping : mc.options.keyMappings) {
				if (mapping.getName().equals(entry.getKey())) {
					found = mapping;
				}
			}
			if (found == null) {
				throw new IllegalStateException("no key binding named " + entry.getKey());
			}
			savedBinds.putIfAbsent(found, found.saveString());
			bind(found, entry.getValue());
			log("bind " + entry.getKey() + " = " + entry.getValue());
		}
		net.minecraft.client.KeyMapping.resetMapping();
	}

	@SuppressWarnings({"unchecked", "rawtypes"})
	private void applyOptions(Minecraft mc, Scenario target) {
		mc.options.getSoundSourceOptionInstance(SoundSource.MASTER)
				.set(target.masterVolume == null ? 0.0 : target.masterVolume);
		applyBinds(mc, target);
		for (Map.Entry<String, Double> entry : target.options.entrySet()) {
			try {
				Method accessor = Options.class.getMethod(entry.getKey());
				net.minecraft.client.OptionInstance instance = (net.minecraft.client.OptionInstance) accessor.invoke(mc.options);
				Object current = instance.get();
				double wanted = entry.getValue();
				Object value;
				if (current instanceof Integer) {
					value = (int) Math.round(wanted);
				} else if (current instanceof Boolean) {
					value = wanted != 0.0;
				} else if (current instanceof Enum<?> constant) {
					value = constant.getDeclaringClass().getEnumConstants()[(int) Math.round(wanted)];
				} else {
					value = wanted;
				}
				savedOptions.putIfAbsent(entry.getKey(), current);
				instance.set(value);
				log("option " + entry.getKey() + " = " + value + " (was " + current + ", now " + instance.get() + ")");
			} catch (ReflectiveOperationException | RuntimeException e) {
				StringBuilder known = new StringBuilder();
				for (Method m : Options.class.getMethods()) {
					if (m.getParameterCount() == 0 && net.minecraft.client.OptionInstance.class.isAssignableFrom(m.getReturnType())
							&& m.getName().toLowerCase().contains("music")) {
						known.append(' ').append(m.getName());
					}
				}
				throw new IllegalStateException("cannot set option " + entry.getKey() + " (music options:" + known + ")", e);
			}
		}
		// The server hears of the main hand and skin parts only when the options are sent.
		if (!target.options.isEmpty()) {
			mc.options.broadcastOptions();
		}
		for (net.minecraft.world.entity.player.PlayerModelPart part : net.minecraft.world.entity.player.PlayerModelPart.values()) {
			if (target.hideParts.contains(part.name().toLowerCase(java.util.Locale.ROOT))) {
				mc.options.setModelPart(part, false);
				hiddenParts.add(part);
				log("skin part " + part + " off");
			}
		}
		if (!hiddenParts.isEmpty() || target.options.containsKey("chatVisibility")) {
			// The chat, hand, particle and listing options tell the server through Client Information only when
			// the options screen is done: do what its Done button does.
			try {
				Options.class.getMethod("broadcastOptions").invoke(mc.options);
				log("client information sent for the options");
			} catch (ReflectiveOperationException | RuntimeException e) {
				log("cannot broadcast the options: " + e);
			}
		}
		if (target.language != null) {
			savedLanguage = mc.getLanguageManager().getSelected();
			mc.getLanguageManager().setSelected(target.language);
			mc.reloadResourcePacks();
			log("language " + target.language + " (was " + savedLanguage + ")");
			setLanguageCode(mc, target.language);
		}
	}

	/** What the options screen's Done does after a language change: store the code and tell the server (Client Information). */
	private void setLanguageCode(Minecraft mc, String code) {
		try {
			Options.class.getField("languageCode").set(mc.options, code);
			Options.class.getMethod("broadcastOptions").invoke(mc.options);
			log("client information sent for language " + code);
		} catch (ReflectiveOperationException | RuntimeException e) {
			log("cannot broadcast the language: " + e);
		}
	}

	@SuppressWarnings({"unchecked", "rawtypes"})
	private void restoreOptions(Minecraft mc) {
		savedBinds.forEach(this::bind);
		savedBinds.clear();
		net.minecraft.client.KeyMapping.resetMapping();
		for (Map.Entry<String, Object> entry : savedOptions.entrySet()) {
			try {
				Method accessor = Options.class.getMethod(entry.getKey());
				((net.minecraft.client.OptionInstance) accessor.invoke(mc.options)).set(entry.getValue());
			} catch (ReflectiveOperationException | RuntimeException e) {
				log("cannot restore option " + entry.getKey() + ": " + e);
			}
		}
		savedOptions.clear();
		if (!hiddenParts.isEmpty()) {
			hiddenParts.forEach(part -> mc.options.setModelPart(part, true));
			hiddenParts.clear();
		}
		if (savedLanguage != null) {
			mc.getLanguageManager().setSelected(savedLanguage);
			mc.reloadResourcePacks();
			setLanguageCode(mc, savedLanguage);
			savedLanguage = null;
		}
	}

	private void finishScenario(Minecraft mc) {
		Capture.recordSounds(false);
		mc.options.setCameraType(net.minecraft.client.CameraType.FIRST_PERSON);
		mc.options.hideGui = false;
		releaseKeys(mc);
		if (mc.screen != null) {
			mc.player.closeContainer();
			mc.setScreen(null);
		}
		restoreOptions(mc);
		if (scenario.entityUseProbe) {
			writeExtra("entity-use-probe.json", EntityUseProbe.run(mc));
			writeExtra("block-probe.json", BlockProbe.run(mc));
		}
		if (scenario.blockUseProbe) {
			writeExtra("block-use-probe.json", BlockUseProbe.run(mc));
		}
		removeTargets(mc);
		removeMount(mc);
		serverMobs.clear();
		serverVehicle = null;
		if (!scenario.cleanup.isEmpty()) {
			runCommands(mc, scenario.cleanup);
		}
		IntegratedServer fakeServer = mc.getSingleplayerServer();
		if (fakeServer != null) {
			fakeServer.execute(() -> FakePlayer.removeAll(fakeServer));
		}
		write();
		next(mc);
	}

	/** Runs vanilla commands on the integrated server as the console, so targets are written @p or @a. */
	private void runCommands(Minecraft mc, List<String> commands) {
		IntegratedServer server = mc.getSingleplayerServer();
		List<String> copy = new ArrayList<>(commands);
		server.execute(() -> {
			for (String command : copy) {
				server.getCommands().performPrefixedCommand(server.createCommandSourceStack(), command);
			}
		});
	}

	/** Called once the frame is drawn: what the player holds now is what that frame shows. */
	public void afterFrame(Minecraft mc) {
		frames++;
		if (lateShots.isEmpty() || mc.player == null) {
			return;
		}
		for (String name : lateShots) {
			takeShot(mc, name);
		}
		lateShots.clear();
	}

	private void stall() {
		for (Scenario.Event event : scenario.events) {
			if (event.tick == tick && event.stallMs > 0) {
				try {
					Thread.sleep(event.stallMs);
				} catch (InterruptedException e) {
					throw new IllegalStateException(e);
				}
			}
		}
	}

	private void putFrameView(Minecraft mc, Map<String, Object> state) {
		try {
			Object delta = findMethod(Minecraft.class, "getDeltaTracker").invoke(mc);
			Method partial = delta.getClass().getMethod("getGameTimeDeltaPartialTick", boolean.class);
			partial.setAccessible(true);
			state.put("partial_tick", partial.invoke(delta, false));
			Object camera = findMethod(mc.gameRenderer.getClass(), "getMainCamera").invoke(mc.gameRenderer);
			Vec3 at = (Vec3) findMethod(camera.getClass(), "position").invoke(camera);
			state.put("camera_pos", new double[] {at.x, at.y, at.z});
		} catch (ReflectiveOperationException e) {
			log("no frame view: " + e);
		}
	}

	/** Asks the game to save its current frame with its normal screenshot function. */
	private void takeShot(Minecraft mc, String name) {
		File own = new File(mc.gameDirectory, "oracle-shots/" + (shotCounter++));
		pendingShots.put(name, own);
		new File(own, "screenshots").mkdirs();
		Screenshot.grab(own, mc.getMainRenderTarget(), message -> { });
		writeShotState(mc, name);
		log("screenshot " + name + " at_ms=" + System.currentTimeMillis());
	}

	/** Every mob effect's colour, from the real registry, for the Mako side's icon ordering. */
	private void writeEffectColors() {
		Map<String, Object> colors = new LinkedHashMap<>();
		for (Identifier id : BuiltInRegistries.MOB_EFFECT.keySet()) {
			colors.put(id.toString(), BuiltInRegistries.MOB_EFFECT.getValue(id).getColor());
		}
		File file = new File(new File(outDir, "screenshots"), "effect-colors.json");
		file.getParentFile().mkdirs();
		try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(colors, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + file, e);
		}
	}

	/** The scenario whose light has been written (the light of a scene does not change between its frames). */
	private String lightWrittenFor;

	/**
	 * The real client's sky and block light of every chunk column the scenario's blocks and the player touch, for
	 * the oracle's y 0 to 31, as one hex digit per cell (index (y * 16 + z) * 16 + x), so the Mako side can draw
	 * with the same light the real client has. Read through the level's public brightness lookup by name.
	 */
	private void writeLight(Minecraft mc) {
		if (scenario.name.equals(lightWrittenFor)) {
			return;
		}
		lightWrittenFor = scenario.name;
		try {
			int minX = (int) Math.floor(scenario.start.x);
			int maxX = minX;
			int minZ = (int) Math.floor(scenario.start.z);
			int maxZ = minZ;
			for (Scenario.Box box : scenario.blocks) {
				minX = Math.min(minX, Math.min(box.from[0], box.to[0]));
				maxX = Math.max(maxX, Math.max(box.from[0], box.to[0]));
				minZ = Math.min(minZ, Math.min(box.from[2], box.to[2]));
				maxZ = Math.max(maxZ, Math.max(box.from[2], box.to[2]));
			}
			Class<?> layerClass = Class.forName("net.minecraft.world.level.LightLayer");
			Object sky = null;
			Object block = null;
			for (Object constant : layerClass.getEnumConstants()) {
				if (constant.toString().equals("SKY")) {
					sky = constant;
				} else if (constant.toString().equals("BLOCK")) {
					block = constant;
				}
			}
			Method brightness = mc.level.getClass().getMethod("getBrightness", layerClass, BlockPos.class);
			List<Object> chunks = new ArrayList<>();
			for (int cx = Math.floorDiv(minX, 16); cx <= Math.floorDiv(maxX, 16); cx++) {
				for (int cz = Math.floorDiv(minZ, 16); cz <= Math.floorDiv(maxZ, 16); cz++) {
					StringBuilder skyText = new StringBuilder();
					StringBuilder blockText = new StringBuilder();
					for (int y = 0; y < 32; y++) {
						for (int z = 0; z < 16; z++) {
							for (int x = 0; x < 16; x++) {
								BlockPos pos = new BlockPos(cx * 16 + x, y, cz * 16 + z);
								skyText.append(Character.forDigit((Integer) brightness.invoke(mc.level, sky, pos), 16));
								blockText.append(Character.forDigit((Integer) brightness.invoke(mc.level, block, pos), 16));
							}
						}
					}
					Map<String, Object> chunk = new LinkedHashMap<>();
					chunk.put("x", cx);
					chunk.put("z", cz);
					chunk.put("sky", skyText.toString());
					chunk.put("block", blockText.toString());
					chunks.add(chunk);
				}
			}
			Map<String, Object> out = new LinkedHashMap<>();
			out.put("chunks", chunks);
			File file = new File(new File(outDir, "screenshots"), scenario.name + ".light.json");
			file.getParentFile().mkdirs();
			try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
				gson.toJson(out, writer);
			}
		} catch (ReflectiveOperationException | IOException | RuntimeException e) {
			log("no light dump: " + e);
		}
	}

	/** The numbers the HUD draws, next to the picture, so the Mako side can show the same values. */
	private void writeShotState(Minecraft mc, String name) {
		writeLight(mc);
		LocalPlayer p = mc.player;
		Map<String, Object> state = new LinkedHashMap<>();
		state.put("name", p.getName().getString());
		state.put("health", p.getHealth());
		state.put("absorption", p.getAbsorptionAmount());
		state.put("food", p.getFoodData().getFoodLevel());
		state.put("saturation", p.getFoodData().getSaturationLevel());
		state.put("air", p.getAirSupply());
		state.put("armor", p.getArmorValue());
		state.put("frozen", p.getTicksFrozen());
		state.put("selected", p.getInventory().getSelectedSlot());
		// The walk phase and bob amount the hand and camera sway with (view bobbing on).
		state.put("walk_dist_o", floatField(p, "walkDistO"));
		state.put("walk_dist", floatField(p, "walkDist"));
		state.put("bob_o", floatField(p, "bobO"));
		state.put("bob", floatField(p, "bob"));
		if (scenario != null && scenario.shotAfterFrame) {
			putFrameView(mc, state);
			state.put("fov_modifier", floatField(mc.gameRenderer, "fovModifier"));
			state.put("old_fov_modifier", floatField(mc.gameRenderer, "oldFovModifier"));
		}
		// Where a player who lies in a bed is, so the shot harness can lie down too.
		if (p.isSleeping()) {
			state.put("sleeping_at", List.of(p.getX(), p.getY(), p.getZ()));
		}
		// The glint scrolls with this clock (System.nanoTime, the one Util.getMillis reads): taken as the shot is asked for.
		state.put("nano_millis", System.nanoTime() / 1_000_000L);
		if (p.getVehicle() instanceof LivingEntity vehicle) {
			state.put("vehicle_health", vehicle.getHealth());
			state.put("vehicle_max_health", vehicle.getMaxHealth());
			try {
				// The bar the HUD draws while the rider charges a jump (reached by name: it is not part of the oracle's mixins).
				state.put("jump_scale", (Float) findMethod(LocalPlayer.class, "getJumpRidingScale").invoke(p));
			} catch (ReflectiveOperationException e) {
				log("no jump bar value: " + e);
			}
			try {
				// A camel resting from its dash draws the cooldown bar while this is above 0.
				state.put("jump_cooldown", vehicle.getClass().getMethod("getJumpCooldown").invoke(vehicle));
			} catch (ReflectiveOperationException | RuntimeException ignored) {
				// the mob has no dash rest
			}
		}
		List<Map<String, Object>> effects = effectsState(p);
		int i = 0;
		for (MobEffectInstance effect : p.getActiveEffects()) {
			Map<String, Object> entry = effects.get(i++);
			entry.put("color", effect.getEffect().value().getColor());
			entry.put("icon", effect.showIcon());
			entry.put("ambient", effect.isAmbient());
			entry.put("particles", effect.isVisible());
		}
		state.put("effects", effects);
		for (Entity e : mc.level.entitiesForRendering()) {
			if (e instanceof net.minecraft.world.entity.boss.enderdragon.EndCrystal crystal) {
				state.put("crystal_time", crystal.time);
			}
		}
		if (scenario.lightProbe.length > 0) {
			state.put("light", probedLight(mc));
		}
		if (scenario.lightBoxes.length > 0) {
			state.put("light_boxes", boxedLight(mc));
		}
		try {
			// The levels the sky, fog and clouds are drawn with (the client's smoothed values at the frame's partial tick).
			state.put("rain_level", (Float) findMethod(mc.level.getClass(), "getRainLevel", float.class).invoke(mc.level, 1.0F));
			state.put("thunder_level", (Float) findMethod(mc.level.getClass(), "getThunderLevel", float.class).invoke(mc.level, 1.0F));
			state.put("day_time", (Long) findMethod(mc.level.getClass(), "getDayTime").invoke(mc.level));
			// The world age the banner wave and the block animations run on.
			Object levelData = findMethod(mc.level.getClass(), "getLevelData").invoke(mc.level);
			state.put("game_time", (Long) findMethod(levelData.getClass(), "getGameTime").invoke(levelData));
		} catch (ReflectiveOperationException e) {
			log("no weather levels: " + e);
		}
		File file = new File(new File(outDir, "screenshots"), name + ".state.json");
		file.getParentFile().mkdirs();
		try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(state, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + file, e);
		}
	}

	/** Moves the file the game wrote (it saves on another thread, under a timestamp name) into the output folder. */
	private void collectShot(Minecraft mc) {
		java.util.Iterator<Map.Entry<String, File>> it = pendingShots.entrySet().iterator();
		while (it.hasNext()) {
			Map.Entry<String, File> shot = it.next();
			File dir = new File(shot.getValue(), "screenshots");
			for (String name : pngNames(dir)) {
				File to = new File(new File(outDir, "screenshots"), shot.getKey() + ".png");
				to.getParentFile().mkdirs();
				try {
					Files.move(new File(dir, name).toPath(), to.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
				} catch (IOException e) {
					continue;
				}
				it.remove();
				break;
			}
		}
	}

	private static Set<String> pngNames(File dir) {
		Set<String> names = new java.util.HashSet<>();
		String[] listed = dir.list((d, n) -> n.endsWith(".png"));
		if (listed != null) {
			names.addAll(Arrays.asList(listed));
		}
		return names;
	}

	private static String stateId(BlockState state) {
		StringBuilder out = new StringBuilder(blockId(state.getBlock()));
		List<String> props = new ArrayList<>();
		for (Map.Entry<Property<?>, Comparable<?>> entry : state.getValues().entrySet()) {
			props.add(entry.getKey().getName() + "=" + valueName(entry.getKey(), entry.getValue()));
		}
		if (!props.isEmpty()) {
			out.append('[');
			out.append(String.join(",", props));
			out.append(']');
		}
		return out.toString();
	}

	private static String packetWire(Packet<?> packet) {
		RegistryAccess registries = Minecraft.getInstance().level.registryAccess();
		try {
			Field field = packet.getClass().getDeclaredField("STREAM_CODEC");
			field.setAccessible(true);
			Object codec = field.get(null);
			RegistryFriendlyByteBuf buf = new RegistryFriendlyByteBuf(Unpooled.buffer(), registries);
			encode(codec, buf, packet);
			return hex(buf);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot serialize " + packet.getClass().getName(), e);
		}
	}

	@SuppressWarnings("unchecked")
	private static ClientboundSetEntityMotionPacket roundTrip(ClientboundSetEntityMotionPacket packet) {
		RegistryAccess registries = Minecraft.getInstance().level.registryAccess();
		try {
			Field field = packet.getClass().getDeclaredField("STREAM_CODEC");
			field.setAccessible(true);
			StreamCodec<FriendlyByteBuf, ClientboundSetEntityMotionPacket> codec =
					(StreamCodec<FriendlyByteBuf, ClientboundSetEntityMotionPacket>) field.get(null);
			RegistryFriendlyByteBuf buf = new RegistryFriendlyByteBuf(Unpooled.buffer(), registries);
			codec.encode(buf, packet);
			return codec.decode(buf);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot round-trip " + packet.getClass().getName(), e);
		}
	}

	@SuppressWarnings("unchecked")
	private static void encode(Object codec, FriendlyByteBuf buf, Packet<?> packet) {
		((StreamCodec<FriendlyByteBuf, Packet<?>>) codec).encode(buf, packet);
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

	private void boot(Minecraft mc) {
		if (mc.level != null || mc.screen == null) {
			return;
		}
		Options options = mc.options;
		options.pauseOnLostFocus = false;
		options.getSoundSourceOptionInstance(SoundSource.MASTER).set(0.0);
		if (shots) {
			writeEffectColors();
			// Fixed look for screenshots: GUI scale 2, FOV 70, no view bobbing.
			options.guiScale().set(2);
			options.fov().set(70);
			options.bobView().set(false);
		}
		File saves = new File(mc.gameDirectory, "saves/" + WORLD);
		deleteTree(saves);
		LevelSettings info = new LevelSettings(WORLD, GameType.SURVIVAL, Boolean.getBoolean("mako.oracle.hardcore"),
				Boolean.getBoolean("mako.oracle.hardcore") ? Difficulty.HARD : Difficulty.NORMAL, true,
				new GameRules(FeatureFlags.VANILLA_SET), WorldDataConfiguration.DEFAULT);
		mc.createWorldOpenFlows().createFreshLevel(WORLD, info, new WorldOptions(0L, false, false), provider -> {
			HolderLookup.RegistryLookup<FlatLevelGeneratorPreset> presets =
					provider.lookupOrThrow(Registries.FLAT_LEVEL_GENERATOR_PRESET);
			FlatLevelGeneratorSettings settings =
					presets.getOrThrow(FlatLevelGeneratorPresets.THE_VOID).value().settings();
			HolderLookup.RegistryLookup<net.minecraft.world.level.dimension.DimensionType> types =
					provider.lookupOrThrow(Registries.DIMENSION_TYPE);
			Holder<net.minecraft.world.level.dimension.DimensionType> overworld =
					types.getOrThrow(BuiltinDimensionTypes.OVERWORLD);
			Map<ResourceKey<LevelStem>, LevelStem> stems = new HashMap<>();
			stems.put(LevelStem.OVERWORLD, new LevelStem(overworld, new FlatLevelSource(settings)));
			// Scenario folders with "normalworld" in their name get a generator that is not flat, so the
			// client is told the world is not flat (that moves the sky's horizon).
			if (System.getProperty("mako.oracle.scenarios", "").contains("normalworld")) {
				// The End's generator under the overworld's sky: nothing but air a few hundred
				// blocks out from the middle, so the whole sky shows down past the horizon.
				stems.put(LevelStem.OVERWORLD, new LevelStem(overworld, new NoiseBasedChunkGenerator(
						new FixedBiomeSource(provider.lookupOrThrow(Registries.BIOME).getOrThrow(Biomes.PLAINS)),
						provider.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.END))));
			}
			// Scenario folders with "dimension" in their name change dimension, so the Nether and
			// the End exist too, with the game's own generators (a flat generator in them crashed
			// the server on the first chunk, which left the client waiting forever).
			if (System.getProperty("mako.oracle.scenarios", "").contains("dimension")) {
				Map<ResourceKey<LevelStem>, LevelStem> vanilla =
						WorldPresets.createNormalWorldDimensions(provider).dimensions();
				stems.put(LevelStem.NETHER, vanilla.get(LevelStem.NETHER));
				stems.put(LevelStem.END, vanilla.get(LevelStem.END));
			}
			return new WorldDimensions(stems);
		}, mc.screen);
		phase = Phase.WAIT_WORLD;
		log("creating oracle world");
	}

	private void next(Minecraft mc) {
		previous = scenario;
		index++;
		if (index >= scenarioFiles.size()) {
			phase = Phase.DONE;
			log("all scenarios recorded");
			mc.stop();
			return;
		}
		File file = scenarioFiles.get(index);
		try (Reader reader = Files.newBufferedReader(file.toPath(), StandardCharsets.UTF_8)) {
			scenario = gson.fromJson(reader, Scenario.class);
			seenParticles.clear();
		} catch (IOException e) {
			throw new IllegalStateException("cannot read " + file, e);
		}
		scenario.validate(file.getName());
		log("scenario " + scenario.name);
		phase = Phase.SETUP;
	}

	/** The dimension a scenario runs in: its "dimension" field, the overworld when it has none. */
	private static ResourceKey<Level> dimensionOf(Scenario s) {
		return s == null || s.dimension == null ? Level.OVERWORLD
				: ResourceKey.create(Registries.DIMENSION, Identifier.parse(s.dimension));
	}

	/**
	 * The player is in another dimension than the scenario wants: put a stone platform under the
	 * target spot first (the Nether and End have their own terrain), then move the player there
	 * with the game's own command. The setup goes on when the client has arrived.
	 */
	private void hop(Minecraft mc, ResourceKey<Level> want) {
		IntegratedServer server = mc.getSingleplayerServer();
		Scenario target = scenario;
		phase = Phase.HOP;
		hopped = true;
		waited = 0;
		log("moving to " + want);
		server.execute(() -> {
			ServerLevel world = server.getLevel(want);
			Scenario.Box platform = new Scenario.Box();
			platform.from = new int[] {-4, 99, -4};
			platform.to = new int[] {4, 99, 4};
			Scenario.Box air = new Scenario.Box();
			air.from = new int[] {-4, 100, -4};
			air.to = new int[] {4, 104, 4};
			if (!want.equals(Level.OVERWORLD)) {
				fill(world, platform, Blocks.STONE.defaultBlockState());
				fill(world, air, Blocks.AIR.defaultBlockState());
			}
			String where = want.equals(Level.OVERWORLD) ? "minecraft:overworld" : target.dimension;
			double y = want.equals(Level.OVERWORLD) ? 4.0 : 100.0;
			server.getCommands().performPrefixedCommand(server.createCommandSourceStack(),
					"execute as @a in " + where + " run tp @s 0.5 " + y + " 0.5 0 0");
		});
	}

	private void setup(Minecraft mc) {
		IntegratedServer server = mc.getSingleplayerServer();
		Scenario clear = previous;
		Scenario target = scenario;
		ResourceKey<Level> wanted = dimensionOf(target);
		if (!mc.level.dimension().equals(wanted)) {
			hop(mc, wanted);
			return;
		}
		boolean hoppedNow = hopped;
		hopped = false;
		phase = Phase.WAIT_SETUP;
		waited = 0;
		MultiPlayerGameModeAccessor digging = (MultiPlayerGameModeAccessor) mc.gameMode;
		digging.makoSetBreaking(false);
		digging.makoSetCooldown(0);
		digging.makoSetProgress(0.0F);
		digging.makoSetBreakingPos(null);
		((MinecraftAccessor) mc).makoSetUseCooldown(0);
		mc.player.stopUsingItem();
		mc.player.getInventory().setSelectedSlot(target.selected);
		if (mc.screen != null) {
			mc.player.closeContainer();
			mc.setScreen(null);
		}
		applyOptions(mc, target);
		for (MobEffectInstance effect : new ArrayList<>(mc.player.getActiveEffects())) {
			mc.player.removeEffect(effect.getEffect());
		}
		mc.player.stopFallFlying();
		if (target.fall) {
			mc.player.fallDistance = 0.0F;
		}
		server.execute(() -> {
			ServerLevel world = server.getLevel(wanted);
			if (clear != null) {
				ServerLevel before = server.getLevel(dimensionOf(clear));
				for (Scenario.Box box : clear.blocks) {
					fill(before, box, Blocks.AIR.defaultBlockState());
				}
				if (clear.probe.length > 0) {
					Scenario.Box area = new Scenario.Box();
					area.from = new int[] {-4, 4, -3};
					area.to = new int[] {4, 12, 8};
					fill(world, area, Blocks.AIR.defaultBlockState());
				}
			}
			if (target.dimension != null && !target.blocks.isEmpty()) {
				// The Nether and End have terrain: clear the scenario's whole box first.
				Scenario.Box area = new Scenario.Box();
				int[] lo = {Integer.MAX_VALUE, Integer.MAX_VALUE, Integer.MAX_VALUE};
				int[] hi = {Integer.MIN_VALUE, Integer.MIN_VALUE, Integer.MIN_VALUE};
				for (Scenario.Box box : target.blocks) {
					for (int i = 0; i < 3; i++) {
						lo[i] = Math.min(lo[i], Math.min(box.from[i], box.to[i]));
						hi[i] = Math.max(hi[i], Math.max(box.from[i], box.to[i]));
					}
				}
				area.from = new int[] {lo[0] - 1, lo[1], lo[2] - 1};
				area.to = new int[] {hi[0] + 1, hi[1] + 10, hi[2] + 1};
				fill(world, area, Blocks.AIR.defaultBlockState());
			}
			for (Scenario.Box box : target.blocks) {
				fill(world, box, parseState(box.state));
			}
			ServerPlayer player = server.getPlayerList().getPlayers().get(0);
			if (player.getVehicle() != null) {
				player.stopRiding();
			}
			player.getFoodData().setFoodLevel(target.food);
			player.setHealth(20.0F);
			if (target.fall || hoppedNow) {
				player.fallDistance = 0.0F;
			}
			player.clearFire();
			player.stopFallFlying();
			player.removeAllEffects();
			for (Object[] added : modifiersAdded) {
				AttributeInstance instance = player.getAttribute((Holder<Attribute>) added[0]);
				instance.removeModifier((Identifier) added[1]);
			}
			modifiersAdded.clear();
			player.addEffect(new MobEffectInstance(BuiltInRegistries.MOB_EFFECT
					.getOrThrow(ResourceKey.create(Registries.MOB_EFFECT, Identifier.parse("minecraft:fire_resistance"))),
					1000000, 0, false, false));
			for (Scenario.Effect effect : target.effects) {
				player.addEffect(new MobEffectInstance(effectHolder(effect.effect), effect.duration,
						effect.amplifier, false, false));
			}
			for (Scenario.Attribute spec : target.attributes) {
				Holder<Attribute> attribute = attributeHolder(spec.name);
				AttributeModifier modifier = new AttributeModifier(Identifier.fromNamespaceAndPath("mako",
						"oracle-" + spec.uuid), spec.amount, operation(spec.operation));
				player.getAttribute(attribute).addTransientModifier(modifier);
				modifiersAdded.add(new Object[] {attribute, modifier.id()});
			}
			if (player.containerMenu != player.inventoryMenu) {
				player.closeContainer();
			}
			for (Scenario.MapSpec spec : target.maps) {
				createMap(world, spec);
			}
			player.getInventory().clearContent();
			player.containerMenu.setCarried(ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.HEAD, ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.CHEST, ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.LEGS, ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.FEET, ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.OFFHAND, ItemStack.EMPTY);
			if (target.offhand != null) {
				player.setItemSlot(EquipmentSlot.OFFHAND, stack(target.offhand, player.level().registryAccess()));
			}
			for (Scenario.Stack stack : target.inventory) {
				player.getInventory().setItem(stack.slot + 9, stack(stack, player.level().registryAccess()));
			}
			for (Scenario.Stack stack : target.hotbar) {
				player.getInventory().setItem(stack.slot, stack(stack, player.level().registryAccess()));
			}
			for (Scenario.Stack stack : target.armor) {
				player.setItemSlot(ARMOR_SLOTS[stack.slot], stack(stack, player.level().registryAccess()));
			}
			if (target.elytra) {
				player.setItemSlot(EquipmentSlot.CHEST, new ItemStack(item("minecraft:elytra"), 1));
			}
			if (target.riptide) {
				ItemStack trident = new ItemStack(item("minecraft:trident"), 1);
				Holder<Enchantment> riptide = player.level().registryAccess()
						.lookupOrThrow(Registries.ENCHANTMENT)
						.getOrThrow(ResourceKey.create(Registries.ENCHANTMENT,
								Identifier.parse("minecraft:riptide")));
				trident.enchant(riptide, 1);
				player.getInventory().setItem(target.selected, trident);
			}
			GameType mode = target.adventure ? GameType.ADVENTURE
					: target.spectator ? GameType.SPECTATOR
					: target.creative ? GameType.CREATIVE : GameType.SURVIVAL;
			if (mode != modeNow || abilitiesTouched || target.spectatorState) {
				player.setGameMode(mode);
				player.getAbilities().setFlyingSpeed(0.05F);
				player.getAbilities().setWalkingSpeed(0.1F);
				player.onUpdateAbilities();
				modeNow = mode;
				abilitiesTouched = target.spectatorState;
			}
			player.connection.teleport(target.start.x, target.start.y, target.start.z,
					target.start.yaw, target.start.pitch);
		});
	}

	/** Awards statistics to the first player, the way playing would, so the Statistics tabs have content. */
	private static void awardStats(IntegratedServer server, List<Scenario.StatAward> awards) {
		ServerPlayer player = server.getPlayerList().getPlayers().get(0);
		for (Scenario.StatAward award : awards) {
			Identifier id = Identifier.parse(award.id);
			switch (award.kind) {
				case "mined" -> player.awardStat(net.minecraft.stats.Stats.BLOCK_MINED.get(BuiltInRegistries.BLOCK.getValue(id)), award.count);
				case "crafted" -> player.awardStat(net.minecraft.stats.Stats.ITEM_CRAFTED.get(BuiltInRegistries.ITEM.getValue(id)), award.count);
				case "used" -> player.awardStat(net.minecraft.stats.Stats.ITEM_USED.get(BuiltInRegistries.ITEM.getValue(id)), award.count);
				case "broken" -> player.awardStat(net.minecraft.stats.Stats.ITEM_BROKEN.get(BuiltInRegistries.ITEM.getValue(id)), award.count);
				case "picked_up" -> player.awardStat(net.minecraft.stats.Stats.ITEM_PICKED_UP.get(BuiltInRegistries.ITEM.getValue(id)), award.count);
				case "dropped" -> player.awardStat(net.minecraft.stats.Stats.ITEM_DROPPED.get(BuiltInRegistries.ITEM.getValue(id)), award.count);
				case "killed" -> player.awardStat(net.minecraft.stats.Stats.ENTITY_KILLED.get(BuiltInRegistries.ENTITY_TYPE.getValue(id)), award.count);
				case "killed_by" -> player.awardStat(net.minecraft.stats.Stats.ENTITY_KILLED_BY.get(BuiltInRegistries.ENTITY_TYPE.getValue(id)), award.count);
				default -> throw new IllegalStateException("unknown stat kind " + award.kind);
			}
		}
	}

	private static final EquipmentSlot[] ARMOR_SLOTS = {
			EquipmentSlot.FEET, EquipmentSlot.LEGS, EquipmentSlot.CHEST, EquipmentSlot.HEAD};

	private static RegistryFriendlyByteBuf body(Minecraft mc, String hex) {
		return new RegistryFriendlyByteBuf(Unpooled.wrappedBuffer(java.util.HexFormat.of().parseHex(hex)),
				mc.level.registryAccess());
	}

	private void runEvents(Minecraft mc) {
		for (Scenario.Event event : scenario.events) {
			if (event.tick != tick) {
				continue;
			}
			IntegratedServer server = mc.getSingleplayerServer();
			if (!event.commands.isEmpty()) {
				runCommands(mc, event.commands);
			}
			for (String hex : event.clientWaypoint) {
				ClientboundTrackedWaypointPacket.STREAM_CODEC.decode(body(mc, hex)).handle(mc.getConnection());
			}
			for (String hex : event.clientExperience) {
				ClientboundSetExperiencePacket.STREAM_CODEC.decode(body(mc, hex)).handle(mc.getConnection());
			}
			if (event.levelEvent != null) {
				Scenario.LevelEventSpec spec = event.levelEvent;
				server.execute(() -> {
					var pos = new net.minecraft.core.BlockPos(spec.pos[0], spec.pos[1], spec.pos[2]);
					if (spec.global) {
						server.overworld().globalLevelEvent(spec.type, pos, spec.data);
					} else {
						server.overworld().levelEvent(null, spec.type, pos, spec.data);
					}
				});
			}
			if (event.sendParticles != null) {
				Scenario.ParticleSpec spec = event.sendParticles;
				server.execute(() -> {
					var type = (net.minecraft.core.particles.SimpleParticleType) BuiltInRegistries.PARTICLE_TYPE.getValue(Identifier.parse(spec.type));
					server.overworld().sendParticles(type, spec.force, spec.always, spec.pos[0], spec.pos[1], spec.pos[2],
							spec.count, spec.spread[0], spec.spread[1], spec.spread[2], spec.speed);
				});
			}
			if (event.entityEvent != null) {
				Scenario.EntityEventSpec spec = event.entityEvent;
				server.execute(() -> {
					var level = server.overworld();
					if (spec.tag == null) {
						level.broadcastEntityEvent(server.getPlayerList().getPlayers().get(0), (byte) spec.status);
						return;
					}
					for (var entity : level.getAllEntities()) {
						if (entity.getTags().contains(spec.tag)) {
							level.broadcastEntityEvent(entity, (byte) spec.status);
						}
					}
				});
			}
			if (event.awardStats != null) {
				List<Scenario.StatAward> awards = event.awardStats;
				server.execute(() -> awardStats(server, awards));
			}
			if (event.serverFakePlayer != null) {
				Scenario.FakePlayerSpec fake = event.serverFakePlayer;
				server.execute(() -> {
					try {
						if (fake.all) {
							FakePlayer.removeAll(server);
						} else if (fake.remove) {
							FakePlayer.remove(server, fake.name);
						} else if (fake.update) {
							FakePlayer.update(server, fake);
						} else {
							FakePlayer.spawn(server, fake);
						}
					} catch (Exception e) {
						e.printStackTrace();
						log("FAILED fake player " + e);
					}
				});
			}
			if (event.serverBlockEvent != null) {
				Scenario.BlockEventSpec spec = event.serverBlockEvent;
				server.execute(() -> {
					net.minecraft.core.BlockPos at = new net.minecraft.core.BlockPos(spec.pos[0], spec.pos[1], spec.pos[2]);
					net.minecraft.server.level.ServerLevel level = server.overworld();
					level.blockEvent(at, level.getBlockState(at).getBlock(), spec.type, spec.param);
				});
			}
			if (event.serverTabList != null) {
				Scenario.TabText text = event.serverTabList;
				server.execute(() -> server.getPlayerList().broadcastAll(
						new net.minecraft.network.protocol.game.ClientboundTabListPacket(
								Component.literal(text.header), Component.literal(text.footer))));
			}
			if (event.serverSwim != null) {
				server.execute(() -> FakePlayer.swim(event.serverSwim));
			}
			if (event.serverGlide != null) {
				server.execute(() -> FakePlayer.glide(event.serverGlide));
			}
			if (event.serverSwing != null) {
				Scenario.Swing spec = event.serverSwing;
				server.execute(() -> {
					net.minecraft.world.InteractionHand hand = "off".equals(spec.hand)
							? net.minecraft.world.InteractionHand.OFF_HAND : net.minecraft.world.InteractionHand.MAIN_HAND;
					if (spec.self) {
						ServerPlayer player = server.getPlayerList().getPlayers().get(0);
						if (spec.raw) {
							player.connection.send(new net.minecraft.network.protocol.game.ClientboundAnimatePacket(
									player, hand == net.minecraft.world.InteractionHand.OFF_HAND ? 3 : 0));
						} else {
							player.swing(hand, true);
						}
						return;
					}
					for (Entity entity : entities(server.overworld())) {
						if (entity instanceof LivingEntity living
								&& (!(entity instanceof net.minecraft.world.entity.player.Player) || spec.tag != null)
								&& (spec.tag == null || entity.getTags().contains(spec.tag))) {
							living.swing(hand, true);
						}
					}
				});
			}
			if (event.velocity != null) {
				double[] v = event.velocity;
				mc.player.setDeltaMovement(v[0], v[1], v[2]);
			}
			if (event.serverMotion != null) {
				double[] v = event.serverMotion;
				ClientboundSetEntityMotionPacket packet =
						new ClientboundSetEntityMotionPacket(mc.player.getId(), new Vec3(v[0], v[1], v[2]));
				roundTrip(packet).handle(mc.getConnection());
			}
			if (event.serverMob != null) {
				Scenario.Target t = event.serverMob;
				server.execute(() -> {
					ServerLevel level = server.overworld();
					EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(t.name));
					Entity entity = type.create(level, EntitySpawnReason.COMMAND);
					if (entity == null) {
						throw new IllegalStateException("cannot create server mob " + t.name);
					}
					entity.setPos(t.x, t.y, t.z);
					entity.setYRot(0.0F);
					entity.setXRot(0.0F);
					entity.setSilent(true);
					if (entity instanceof Mob mob) {
						mob.setNoAi(true);
						if (t.item != null) {
							mob.setItemSlot(EquipmentSlot.MAINHAND, new ItemStack(item(t.item), 1));
						}
					}
					configureTarget(entity, t);
					level.addFreshEntity(entity);
					serverMobs.add(entity);
				});
			}
			if (Boolean.TRUE.equals(event.serverMobAttack)) {
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					for (Entity entity : serverMobs) {
						if (entity instanceof Mob mob) {
							mob.doHurtTarget(server.overworld(), player);
						}
					}
				});
			}
			if (event.respawn && mc.getConnection() != null) {
				mc.getConnection().send(new ServerboundClientCommandPacket(
						ServerboundClientCommandPacket.Action.PERFORM_RESPAWN));
			}
			if (event.heldSlot != null) {
				int slot = event.heldSlot;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					player.getInventory().setSelectedSlot(slot);
					player.connection.send(new ClientboundSetHeldSlotPacket(slot));
				});
			}
			if (event.effect != null) {
				Scenario.Effect effect = event.effect;
				server.execute(() -> serverPlayer(mc).addEffect(new MobEffectInstance(
						effectHolder(effect.effect), effect.duration, effect.amplifier, false, false)));
			}
			if (event.removeEffect != null) {
				String name = event.removeEffect;
				server.execute(() -> serverPlayer(mc).removeEffect(effectHolder(name)));
			}
			if (event.abilities != null) {
				Scenario.Abilities spec = event.abilities;
				abilitiesTouched = true;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					Abilities abilities = player.getAbilities();
					if (spec.allow != null) {
						abilities.mayfly = spec.allow;
					}
					if (spec.flying != null) {
						abilities.flying = spec.flying;
					}
					if (spec.flySpeed != null) {
						abilities.setFlyingSpeed(spec.flySpeed);
					}
					if (spec.walkSpeed != null) {
						abilities.setWalkingSpeed(spec.walkSpeed);
					}
					if (spec.invulnerable != null) {
						abilities.invulnerable = spec.invulnerable;
					}
					player.onUpdateAbilities();
				});
			}
			if (event.attribute != null) {
				Scenario.Attribute spec = event.attribute;
				Holder<Attribute> attribute = attributeHolder(spec.name);
				AttributeModifier modifier = new AttributeModifier(Identifier.fromNamespaceAndPath("mako",
						"oracle-" + spec.uuid), spec.amount, operation(spec.operation));
				server.execute(() -> {
					AttributeInstance instance = serverPlayer(mc).getAttribute(attribute);
					if (spec.remove) {
						instance.removeModifier(modifier.id());
					} else {
						instance.addTransientModifier(modifier);
						modifiersAdded.add(new Object[] {attribute, modifier.id()});
					}
				});
			}
			if (Boolean.TRUE.equals(event.mount)) {
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					Entity boat = EntityType.OAK_BOAT.create(player.level(), EntitySpawnReason.COMMAND);
					boat.setPos(player.getX(), player.getY() - 0.2, player.getZ());
					player.level().addFreshEntity(boat);
					player.startRiding(boat);
				});
			}
			if (event.serverMount != null) {
				Scenario.Mount m = event.serverMount;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(m.name));
					Entity entity = type.create(player.level(), EntitySpawnReason.COMMAND);
					if (entity == null) {
						throw new IllegalStateException("cannot create server mount " + m.name);
					}
					entity.setPos(m.x, m.y, m.z);
					entity.setYRot(m.yaw);
					entity.setXRot(0.0F);
					configureMount(entity, m);
					player.level().addFreshEntity(entity);
					seatPassenger(player.level(), entity, m);
					if (!player.startRiding(entity)) {
						log("the server refused to seat the player on " + m.name);
					}
				});
			}
			if (event.serverVehicle != null) {
				Scenario.Mount m = event.serverVehicle;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(m.name));
					Entity entity = type.create(player.level(), EntitySpawnReason.COMMAND);
					if (entity == null) {
						throw new IllegalStateException("cannot create server vehicle " + m.name);
					}
					entity.setPos(m.x, m.y, m.z);
					entity.setYRot(m.yaw);
					entity.setXRot(0.0F);
					configureMount(entity, m);
					player.level().addFreshEntity(entity);
					seatPassenger(player.level(), entity, m);
					serverVehicle = entity;
				});
			}
			if (Boolean.TRUE.equals(event.serverRide)) {
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					if (serverVehicle == null || !player.startRiding(serverVehicle)) {
						log("the server refused to seat the player on its vehicle");
					}
				});
			}
			if (event.serverVehicleMove != null) {
				Scenario.Position p = event.serverVehicleMove;
				server.execute(() -> serverPlayer(mc).connection.send(
						new net.minecraft.network.protocol.game.ClientboundMoveVehiclePacket(
								new Vec3(p.x, p.y, p.z), p.yaw, p.pitch)));
			}
			if (event.serverPosition != null) {
				Scenario.Position p = event.serverPosition;
				server.execute(() -> serverPlayer(mc).connection.teleport(p.x, p.y, p.z, p.yaw, p.pitch));
			}
			if (Boolean.TRUE.equals(event.serverDismount)) {
				server.execute(() -> serverPlayer(mc).stopRiding());
			}
			if (event.serverBlock != null) {
				Scenario.ServerBlock block = event.serverBlock;
				server.execute(() -> server.overworld().setBlock(new BlockPos(block.pos[0], block.pos[1], block.pos[2]),
						parseState(block.state), block.silent ? 0 : Block.UPDATE_ALL));
			}
			if (event.ui != null) {
				ui(mc, event.ui);
			}
			if (event.open != null) {
				Scenario.Window window = event.open;
				server.execute(() -> openWindow(mc, window));
			}
			if (event.set != null) {
				Scenario.Stack spec = event.set;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					AbstractContainerMenu menu = spec.container ? player.containerMenu : player.inventoryMenu;
					menu.getSlot(spec.slot).set(spec.item == null || spec.item.isEmpty() || spec.count == 0
							? ItemStack.EMPTY : stack(spec, player.level().registryAccess()));
					menu.broadcastChanges();
				});
			}
			if (event.serverClose) {
				server.execute(() -> serverPlayer(mc).closeContainer());
			}
			if (event.cooldown != null) {
				Scenario.Cooldown cooldown = event.cooldown;
				server.execute(() -> serverPlayer(mc).getCooldowns()
						.addCooldown(new ItemStack(item(cooldown.item)), cooldown.ticks));
			}
			if (event.command != null) {
				String command = event.command;
				server.execute(() -> {
					server.getCommands().performPrefixedCommand(server.createCommandSourceStack(), command);
					serverPlayer(mc).containerMenu.broadcastChanges();
				});
			}
			if (event.trade != null) {
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					var villagers = player.level().getEntities(EntityType.VILLAGER,
							player.getBoundingBox().inflate(8.0), e -> true);
					if (villagers.isEmpty()) {
						throw new IllegalStateException("no villager to trade with");
					}
					player.interactOn(villagers.get(0), net.minecraft.world.InteractionHand.MAIN_HAND);
				});
			}
			if (event.gamemode != null) {
				GameType mode = GameType.byName(event.gamemode);
				abilitiesTouched = true;
				modeNow = mode;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					player.setGameMode(mode);
					player.onUpdateAbilities();
				});
			}
		}
	}

	private static Holder<Attribute> attributeHolder(String name) {
		return switch (name == null ? "" : name) {
			case "health" -> Attributes.MAX_HEALTH;
			case "gravity" -> Attributes.GRAVITY;
			case "jump_strength" -> Attributes.JUMP_STRENGTH;
			case "step_height" -> Attributes.STEP_HEIGHT;
			case "scale" -> Attributes.SCALE;
			case "safe_fall_distance" -> Attributes.SAFE_FALL_DISTANCE;
			case "sneaking_speed" -> Attributes.SNEAKING_SPEED;
			case "block_break_speed" -> Attributes.BLOCK_BREAK_SPEED;
			case "mining_efficiency" -> Attributes.MINING_EFFICIENCY;
			case "submerged_mining_speed" -> Attributes.SUBMERGED_MINING_SPEED;
			default -> Attributes.MOVEMENT_SPEED;
		};
	}

	private static AttributeModifier.Operation operation(String name) {
		return switch (name) {
			case "add_value", "addition" -> AttributeModifier.Operation.ADD_VALUE;
			case "multiply_value", "add_multiplied_base" -> AttributeModifier.Operation.ADD_MULTIPLIED_BASE;
			case "add_multiplied_total", "multiply_total" -> AttributeModifier.Operation.ADD_MULTIPLIED_TOTAL;
			default -> throw new IllegalStateException("unknown attribute operation " + name);
		};
	}

	private static Holder<MobEffect> effectHolder(String name) {
		return BuiltInRegistries.MOB_EFFECT.getOrThrow(ResourceKey.create(Registries.MOB_EFFECT,
				Identifier.parse(name)));
	}

	private static ItemStack stack(Scenario.Stack spec, RegistryAccess registryAccess) {
		ItemStack stack = new ItemStack(item(spec.item), spec.count);
		for (Scenario.Ench ench : spec.ench) {
			Holder<Enchantment> holder = registryAccess
					.lookupOrThrow(Registries.ENCHANTMENT)
					.getOrThrow(ResourceKey.create(Registries.ENCHANTMENT, Identifier.parse(ench.id)));
			stack.enchant(holder, ench.level);
		}
		if (spec.damage != null) {
			stack.setDamageValue(spec.damage);
		}
		if (spec.mapId != null) {
			try {
				Class<?> idClass = Class.forName("net.minecraft.world.level.saveddata.maps.MapId");
				Object id = idClass.getConstructor(int.class).newInstance(spec.mapId);
				@SuppressWarnings({"unchecked", "rawtypes"})
				net.minecraft.core.component.DataComponentType type = DataComponents.MAP_ID;
				stack.set(type, id);
			} catch (ReflectiveOperationException e) {
				throw new IllegalStateException("cannot set the map id", e);
			}
		}
		if (spec.customName != null) {
			stack.set(DataComponents.CUSTOM_NAME, Component.literal(spec.customName));
		}
		if (spec.unbreakable) {
			stack.set(DataComponents.UNBREAKABLE, Unit.INSTANCE);
		}
		if (spec.potion != null) {
			stack.set(DataComponents.POTION_CONTENTS, new net.minecraft.world.item.alchemy.PotionContents(registryAccess
					.lookupOrThrow(Registries.POTION)
					.getOrThrow(ResourceKey.create(Registries.POTION, Identifier.parse(spec.potion)))));
		}
		if (spec.bundle != null) {
			List<ItemStack> contents = new ArrayList<>();
			for (Scenario.Stack inner : spec.bundle) {
				contents.add(stack(inner, registryAccess));
			}
			stack.set(DataComponents.BUNDLE_CONTENTS, new net.minecraft.world.item.component.BundleContents(contents));
		}
		return stack;
	}

	/** Creates map data with a known picture under the scenario's fixed id (by reflection, no mapping lookups). */
	private static void createMap(ServerLevel world, Scenario.MapSpec spec) {
		try {
			Class<?> dataClass = Class.forName("net.minecraft.world.level.saveddata.maps.MapItemSavedData");
			Method create = null;
			for (Method m : dataClass.getMethods()) {
				if (m.getName().equals("createFresh") && m.getParameterCount() == 6) {
					create = m;
				}
			}
			if (create == null) {
				throw new NoSuchMethodException("MapItemSavedData.createFresh");
			}
			Object data = create.invoke(null, (double) spec.x, (double) spec.z, (byte) spec.scale,
					spec.tracking, false, world.dimension());
			// Locked, so the server does not repaint the map from the world while it is held.
			if (!spec.unlocked) {
				data = dataClass.getMethod("locked").invoke(data);
			}
			byte[] colors = (byte[]) dataClass.getField("colors").get(data);
			for (int y = 0; y < 128; y++) {
				for (int x = 0; x < 128; x++) {
					colors[y * 128 + x] = (byte) (((y / 8) * 16 + x / 8) % 248);
				}
			}
			if (!spec.decorations.isEmpty()) {
				Class<?> typesClass = Class.forName("net.minecraft.world.level.saveddata.maps.MapDecorationTypes");
				Method add = null;
				StringBuilder seen = new StringBuilder();
				for (Method m : dataClass.getDeclaredMethods()) {
					if (m.getName().toLowerCase(java.util.Locale.ROOT).contains("decoration")) {
						seen.append(m.getName()).append('/').append(m.getParameterCount()).append(' ');
					}
					if (m.getName().equals("addDecoration") && m.getParameterCount() == 7) {
						add = m;
						add.setAccessible(true);
					}
				}
				if (add == null) {
					throw new NoSuchMethodException("MapItemSavedData.addDecoration; have " + seen);
				}
				int n = 0;
				for (Scenario.DecorationSpec deco : spec.decorations) {
					Object holder = null;
					String want = deco.type.toUpperCase(java.util.Locale.ROOT);
					String flipped = want.startsWith("BANNER_") ? want.substring(7) + "_BANNER" : want;
					StringBuilder names = new StringBuilder();
					for (Field f : typesClass.getFields()) {
						names.append(f.getName()).append(' ');
						if (holder == null && (f.getName().equals(want) || f.getName().equals(flipped))) {
							holder = f.get(null);
						}
					}
					if (holder == null) {
						throw new NoSuchFieldException(want + "; have " + names);
					}
					add.invoke(data, holder, world, "oracle_marker_" + (n++), deco.x, deco.z, deco.rotation, null);
				}
			}
			Class<?> idClass = Class.forName("net.minecraft.world.level.saveddata.maps.MapId");
			Object id = idClass.getConstructor(int.class).newInstance(spec.id);
			Method set = null;
			for (Method m : world.getClass().getMethods()) {
				if (m.getName().equals("setMapData") && m.getParameterCount() == 2) {
					set = m;
				}
			}
			if (set == null) {
				throw new NoSuchMethodException("Level.setMapData");
			}
			set.invoke(world, id, data);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot create map " + spec.id, e);
		}
	}

	private static Item item(String name) {
		return BuiltInRegistries.ITEM.getValue(Identifier.parse(name));
	}

	private void clearServerEntities(Minecraft mc) {
		IntegratedServer server = mc.getSingleplayerServer();
		if (server == null) {
			return;
		}
		server.execute(() -> {
			List<Entity> snapshot = new ArrayList<>();
			for (ServerLevel level : server.getAllLevels()) {
				for (Entity entity : entities(level)) {
					snapshot.add(entity);
				}
			}
			for (Entity entity : snapshot) {
				if (!(entity instanceof net.minecraft.world.entity.player.Player)) {
					entity.remove(Entity.RemovalReason.DISCARDED);
				}
			}
		});
	}

	private static Iterable<Entity> entities(ServerLevel world) {
		return world.getAllEntities();
	}

	private boolean stuck(String why) {
		if (waited == MAX_WAIT_TICKS) {
			log("setup is waiting for the client: " + why);
		}
		return false;
	}

	private boolean setupVisible(Minecraft mc) {
		LocalPlayer player = mc.player;
		if (removeStrayClientEntities(mc)) {
			return stuck("a stray entity");
		}
		if (!scenario.freeStart && (Math.abs(player.getX() - scenario.start.x) > 1.0E-9
				|| Math.abs(player.getZ() - scenario.start.z) > 1.0E-9)) {
			return stuck("the player is at " + player.getX() + "," + player.getZ());
		}
		for (Scenario.Stack stack : scenario.hotbar) {
			ItemStack seen = mc.player.getInventory().getItem(stack.slot);
			if (seen.isEmpty() || !itemId(seen.getItem()).equals(itemId(item(stack.item)))
					|| seen.getCount() != stack.count) {
				return stuck("hotbar slot " + stack.slot + " holds " + seen);
			}
		}
		if (!handMatches(mc)) {
			return stuck("the held item does not match");
		}
		for (Scenario.Stack stack : scenario.inventory) {
			ItemStack seen = mc.player.getInventory().getItem(stack.slot + 9);
			if (seen.isEmpty() || !itemId(seen.getItem()).equals(itemId(item(stack.item)))
					|| seen.getCount() != stack.count) {
				return false;
			}
		}
		if (scenario.offhand != null) {
			ItemStack seen = mc.player.getItemBySlot(EquipmentSlot.OFFHAND);
			if (seen.isEmpty() || !itemId(seen.getItem()).equals(itemId(item(scenario.offhand.item)))) {
				return stuck("the off hand holds " + seen);
			}
		}
		for (Scenario.Stack stack : scenario.armor) {
			ItemStack seen = mc.player.getItemBySlot(ARMOR_SLOTS[stack.slot]);
			if (seen.isEmpty() || !itemId(seen.getItem()).equals(itemId(item(stack.item)))) {
				return false;
			}
		}
		for (Scenario.Effect effect : scenario.effects) {
			if (!mc.player.hasEffect(effectHolder(effect.effect))) {
				return false;
			}
		}
		for (Scenario.Attribute spec : scenario.attributes) {
			AttributeInstance seen = mc.player.getAttribute(attributeHolder(spec.name));
			if (seen == null || !seen.hasModifier(Identifier.fromNamespaceAndPath("mako", "oracle-" + spec.uuid))) {
				return stuck("attribute " + spec.name + " has not arrived");
			}
		}
		for (Scenario.Box box : scenario.blocks) {
			if (scenario.loose) {
				continue;
			}
			BlockState wanted = parseState(box.state);
			if (!mc.level.getBlockState(new BlockPos(box.from[0], box.from[1], box.from[2])).equals(wanted)
					|| !mc.level.getBlockState(new BlockPos(box.to[0], box.to[1], box.to[2])).equals(wanted)) {
				if (waited == MAX_WAIT_TICKS) {
					log("setup block " + box.state + " at " + Arrays.toString(box.from) + " is "
							+ stateId(mc.level.getBlockState(new BlockPos(box.from[0], box.from[1], box.from[2]))));
				}
				return false;
			}
		}
		return true;
	}

	private boolean handMatches(Minecraft mc) {
		ItemStack held = mc.player.getInventory().getSelectedItem();
		for (Scenario.Stack stack : scenario.hotbar) {
			if (stack.slot == mc.player.getInventory().getSelectedSlot()) {
				return !held.isEmpty() && itemId(held.getItem()).equals(itemId(item(stack.item)));
			}
		}
		return held.isEmpty();
	}

	private static void fill(ServerLevel world, Scenario.Box box, BlockState state) {
		for (int x = Math.min(box.from[0], box.to[0]); x <= Math.max(box.from[0], box.to[0]); x++) {
			for (int y = Math.min(box.from[1], box.to[1]); y <= Math.max(box.from[1], box.to[1]); y++) {
				for (int z = Math.min(box.from[2], box.to[2]); z <= Math.max(box.from[2], box.to[2]); z++) {
					world.setBlock(new BlockPos(x, y, z), state, Block.UPDATE_ALL);
				}
			}
		}
	}

	private static BlockState parseState(String text) {
		int open = text.indexOf('[');
		String name = open < 0 ? text : text.substring(0, open);
		Block block = BuiltInRegistries.BLOCK.getValue(Identifier.parse(name));
		if (block == null) {
			throw new IllegalStateException("unknown block " + name);
		}
		BlockState state = block.defaultBlockState();
		if (open >= 0) {
			if (!text.endsWith("]")) {
				throw new IllegalStateException("bad block state " + text);
			}
			for (String pair : text.substring(open + 1, text.length() - 1).split(",")) {
				String[] kv = pair.split("=", 2);
				if (kv.length != 2) {
					throw new IllegalStateException("bad property " + pair + " in " + text);
				}
				Property<?> property = block.getStateDefinition().getProperty(kv[0]);
				if (property == null) {
					throw new IllegalStateException("no property " + kv[0] + " on " + name);
				}
				state = applyProperty(state, property, kv[1]);
			}
		}
		return state;
	}

	@SuppressWarnings("unchecked")
	private static <T extends Comparable<T>> BlockState applyProperty(BlockState state, Property<T> property,
			String text) {
		T value = property.getValue(text).orElse(null);
		if (value == null) {
			throw new IllegalStateException("bad value " + text + " for " + property.getName());
		}
		return state.setValue(property, value);
	}

	private static String valueName(Property<?> property, Comparable<?> value) {
		return propertyName(property, value);
	}

	@SuppressWarnings("unchecked")
	private static <T extends Comparable<T>> String propertyName(Property<T> property, Comparable<?> value) {
		return property.getName((T) value);
	}

	/** A wheel turn as the window reports it (the handler's method is private). */
	private static void scroll(Minecraft mc, double amount) {
		try {
			java.lang.reflect.Method method = mc.mouseHandler.getClass()
					.getDeclaredMethod("onScroll", long.class, double.class, double.class);
			method.setAccessible(true);
			method.invoke(mc.mouseHandler, mc.getWindow().handle(), 0.0, amount);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot turn the wheel", e);
		}
	}

	/** A key press as the window reports it (the handler's method is private). */
	private static void pressKey(Minecraft mc, int key) {
		try {
			for (java.lang.reflect.Method method : mc.keyboardHandler.getClass().getDeclaredMethods()) {
				Class<?>[] types = method.getParameterTypes();
				if (types.length == 3 && types[0] == long.class && types[1] == int.class && types[2] == KeyEvent.class) {
					method.setAccessible(true);
					method.invoke(mc.keyboardHandler, mc.getWindow().handle(), 1, new KeyEvent(key, 0, 0));
					method.invoke(mc.keyboardHandler, mc.getWindow().handle(), 0, new KeyEvent(key, 0, 0));
					return;
				}
			}
			throw new IllegalStateException("no key handler found");
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot press a key", e);
		}
	}

	private void applyInput(Minecraft mc, Input input) {
		current = input;
		Options o = mc.options;
		o.keyUp.setDown(input.forward);
		o.keyDown.setDown(input.back);
		o.keyLeft.setDown(input.left);
		o.keyRight.setDown(input.right);
		o.keyJump.setDown(input.jump);
		o.keyShift.setDown(input.sneak);
		o.keySprint.setDown(input.sprint);
		o.keyAttack.setDown(input.attackHeld);
		o.keyUse.setDown(input.useHeld);
		o.keyPlayerList.setDown(input.tab);
		if (input.chat && mc.screen == null) {
			KeyMapping.click(o.keyChat.getDefaultKey());
		} else if (!input.chat && mc.screen instanceof ChatScreen) {
			mc.setScreen(null);
		}
		if (input.useClick) {
			KeyMapping.click(o.keyUse.getDefaultKey());
		}
		for (int i = 0; input.scroll != null && i < input.scroll.length; i++) {
			scroll(mc, input.scroll[i]);
		}
		if (input.screenshotKey) {
			pressKey(mc, 291);
		}
		if (input.f1) {
			o.hideGui = !o.hideGui;
		}
		if (input.mouse != null) {
			moveMouse(mc, input.mouse[0], input.mouse[1]);
		}
		for (int i = 0; i < input.f5; i++) {
			KeyMapping.click(o.keyTogglePerspective.getDefaultKey());
		}
		if (input.slot != null) {
			mc.player.getInventory().setSelectedSlot(input.slot);
		}
		for (int key : input.hotbarKeys) {
			KeyMapping.click(o.keyHotbarSlots[key - 1].getDefaultKey());
		}
		if (input.drop) {
			KeyMapping.click(o.keyDrop.getDefaultKey());
		}
		if (input.swap) {
			KeyMapping.click(o.keySwapOffhand.getDefaultKey());
		}
		if (input.click) {
			KeyMapping.click(o.keyAttack.getDefaultKey());
		}
		if (input.pick) {
			KeyMapping.click(o.keyPickItem.getDefaultKey());
		}
		if (input.yaw != null || input.pitch != null) {
			freeLook = false;
		}
		if (input.yaw != null) {
			yaw = input.yaw;
		}
		if (input.pitch != null) {
			pitch = input.pitch;
		}
		if (!scenario.freeLook || input.first && (input.yaw != null || input.pitch != null)) {
			pinRotation(mc);
		}
		if (input.turn != null) {
			mc.player.turn(input.turn[0] / 0.15, input.turn[1] / 0.15);
		}
		if (input.velocity != null) {
			mc.player.setDeltaMovement(input.velocity[0], input.velocity[1], input.velocity[2]);
		}
	}

	private void spawnTargets(Minecraft mc) {
		for (int i = 0; i < scenario.entities.size(); i++) {
			Scenario.Target t = scenario.entities.get(i);
			Entity entity;
			if ("mob".equals(t.type)) {
				EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(t.name));
				entity = type.create(mc.level, EntitySpawnReason.COMMAND);
			} else if ("object".equals(t.type)) {
				EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(t.name));
				entity = type.create(mc.level, EntitySpawnReason.COMMAND);
			} else {
				entity = new RemotePlayer(mc.level, new GameProfile(new UUID(0L, i + 1L), "target" + i));
			}
			if (entity == null) {
				throw new IllegalStateException("cannot create entity " + t.type + " " + t.name);
			}
			configureTarget(entity, t);
			entity.setPos(t.x, t.y, t.z);
			entity.setYRot(0.0F);
			entity.setXRot(0.0F);
			entity.setId(FIRST_ENTITY_ID + i);
			mc.level.addEntity(entity);
			targets.add(entity);
			if (t.passenger != null) {
				EntityType<?> passengerType = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(t.passenger));
				Entity passenger = passengerType.create(mc.level, EntitySpawnReason.COMMAND);
				if (passenger == null) {
					throw new IllegalStateException("cannot create passenger " + t.passenger);
				}
				passenger.setPos(t.x, t.y, t.z);
				passenger.setYRot(0.0F);
				passenger.setXRot(0.0F);
				passenger.setId(FIRST_ENTITY_ID + 100 + i);
				mc.level.addEntity(passenger);
				if (!passenger.startRiding(entity)) {
					throw new IllegalStateException(t.passenger + " cannot ride " + t.name);
				}
				targets.add(passenger);
			}
		}
	}

	private static void configureTarget(Entity entity, Scenario.Target t) {
		if (entity instanceof net.minecraft.world.entity.boss.enderdragon.EndCrystal crystal) {
			// The client starts each crystal at a random time: from 0 the frames can be repeated.
			crystal.time = 0;
			if (t.showBottom != null) {
				crystal.setShowBottom(t.showBottom);
			}
			if (t.beamTarget != null) {
				crystal.setBeamTarget(new net.minecraft.core.BlockPos(t.beamTarget[0], t.beamTarget[1], t.beamTarget[2]));
			}
		}
		if (t.floating) {
			entity.setNoGravity(true);
		}
		if (t.baby != null) {
			String method = "minecraft:armor_stand".equals(t.name) ? "setSmall" : "setBaby";
			invokeBoolean(entity, method, t.baby, t.name + " cannot be a baby");
		}
		if (t.scale != null) {
			if (!(entity instanceof LivingEntity living) || living.getAttribute(Attributes.SCALE) == null) {
				throw new IllegalStateException(t.name + " has no scale attribute");
			}
			living.getAttribute(Attributes.SCALE).setBaseValue(t.scale);
		}
		if (t.saddled && entity instanceof Mob mob) {
			mob.setItemSlot(EquipmentSlot.SADDLE, new ItemStack(item("minecraft:saddle"), 1));
		}
		if (t.harnessed && entity instanceof Mob mob) {
			mob.setItemSlot(EquipmentSlot.BODY, new ItemStack(item("minecraft:white_harness"), 1));
		}
		if (t.tamed) {
			invokeBoolean(entity, "setTamed", true, t.name + " cannot be tamed");
		}
		if (t.owned) {
			try {
				findMethod(entity.getClass(), "setTame", boolean.class, boolean.class).invoke(entity, true, false);
			} catch (ReflectiveOperationException e) {
				throw new IllegalStateException(t.name + " cannot be tamed (setTame)", e);
			}
			try {
				findMethod(entity.getClass(), "setOwner", LivingEntity.class).invoke(entity, Minecraft.getInstance().player);
			} catch (ReflectiveOperationException e) {
				System.out.println("[mako-oracle] owned " + t.name + ": no setOwner(LivingEntity): " + e);
			}
			if (entity instanceof LivingEntity living) {
				living.refreshDimensions();
			}
		}
		if (t.facing >= 0) {
			setFacing(entity, t.facing, t.name);
		}
		if (t.item != null && t.name != null && t.name.endsWith("item_frame")) {
			setFrameItem(entity, new ItemStack(item(t.item), 1), t.name);
		}
		entity.refreshDimensions();
	}

	private static void invokeBoolean(Entity entity, String method, boolean value, String error) {
		try {
			findMethod(entity.getClass(), method, boolean.class).invoke(entity, value);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(error, e);
		}
		if (entity instanceof LivingEntity living) {
			living.refreshDimensions();
		}
	}

	private static void setFacing(Entity entity, int facing, String name) {
		try {
			Method method = findMethod(entity.getClass(), "setDirection", Direction.class);
			method.invoke(entity, Direction.from3DDataValue(facing));
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(name + " cannot face direction " + facing, e);
		}
	}

	private static void setFrameItem(Entity entity, ItemStack stack, String name) {
		try {
			try {
				findMethod(entity.getClass(), "setItem", ItemStack.class).invoke(entity, stack);
			} catch (NoSuchMethodException missing) {
				findMethod(entity.getClass(), "setItem", ItemStack.class, boolean.class)
						.invoke(entity, stack, false);
			}
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(name + " cannot hold an item", e);
		}
	}

	private static Method findMethod(Class<?> type, String name, Class<?>... parameters)
			throws NoSuchMethodException {
		for (Class<?> current = type; current != null; current = current.getSuperclass()) {
			try {
				Method method = current.getDeclaredMethod(name, parameters);
				method.setAccessible(true);
				return method;
			} catch (NoSuchMethodException missing) {
				// Try the superclass.
			}
		}
		throw new NoSuchMethodException(type.getName() + "." + name);
	}

	private void spawnMount(Minecraft mc) {
		Scenario.Mount m = scenario.mount;
		if (m == null) {
			return;
		}
		EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(m.name));
		Entity entity = type.create(mc.level, EntitySpawnReason.COMMAND);
		if (entity == null) {
			throw new IllegalStateException("cannot create mount " + m.name);
		}
		entity.setPos(m.x, m.y, m.z);
		entity.setYRot(m.yaw);
		entity.setXRot(0.0F);
		entity.setId(FIRST_ENTITY_ID + 50);
		configureMount(entity, m);
		mc.level.addEntity(entity);
		mc.player.startRiding(entity);
		mounted = entity;
	}

	private static void configureMount(Entity entity, Scenario.Mount m) {
		if (entity instanceof LivingEntity living) {
			if (m.speed != null && living.getAttribute(Attributes.MOVEMENT_SPEED) != null) {
				living.getAttribute(Attributes.MOVEMENT_SPEED).setBaseValue(m.speed);
			}
			if (m.jump != null && living.getAttribute(Attributes.JUMP_STRENGTH) != null) {
				living.getAttribute(Attributes.JUMP_STRENGTH).setBaseValue(m.jump);
			}
		}
		if (m.saddled && entity instanceof Mob mob) {
			mob.setItemSlot(EquipmentSlot.SADDLE, new ItemStack(item("minecraft:saddle"), 1));
		}
		if (m.harnessed && entity instanceof Mob mob) {
			mob.setItemSlot(EquipmentSlot.BODY, new ItemStack(item("minecraft:white_harness"), 1));
		}
		if (m.tamed) {
			// Horses moved packages across versions; reach setTamed by name instead.
			try {
				entity.getClass().getMethod("setTamed", boolean.class).invoke(entity, true);
			} catch (ReflectiveOperationException e) {
				throw new IllegalStateException(m.name + " cannot be tamed", e);
			}
		}
	}

	private void seatPassenger(ServerLevel level, Entity vehicle, Scenario.Mount m) {
		if (m.passenger == null) {
			return;
		}
		EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(m.passenger));
		Entity rider = type.create(level, EntitySpawnReason.COMMAND);
		rider.setPos(vehicle.getX(), vehicle.getY(), vehicle.getZ());
		if (rider instanceof Mob mob) {
			mob.setNoAi(true);
		}
		level.addFreshEntity(rider);
		if (!rider.startRiding(vehicle)) {
			log("the server refused to seat " + m.passenger);
		}
	}

	private void removeMount(Minecraft mc) {
		if (mounted != null) {
			mc.player.stopRiding();
			mc.level.removeEntity(mounted.getId(), Entity.RemovalReason.DISCARDED);
			mounted = null;
		}
	}

	private static String fieldText(Object target, String name) {
		for (Class<?> type = target.getClass(); type != null; type = type.getSuperclass()) {
			try {
				Field field = type.getDeclaredField(name);
				field.setAccessible(true);
				return String.valueOf(field.get(target));
			} catch (ReflectiveOperationException | RuntimeException ignored) {
				// Try the superclass.
			}
		}
		return null;
	}

	private static Map<String, Object> vehicleState(Entity e) {
		Map<String, Object> v = new LinkedHashMap<>();
		Vec3 motion = e.getDeltaMovement();
		v.put("x", bits(e.getX()));
		v.put("y", bits(e.getY()));
		v.put("z", bits(e.getZ()));
		v.put("motion_x", bits(motion.x));
		v.put("motion_y", bits(motion.y));
		v.put("motion_z", bits(motion.z));
		v.put("yaw", Integer.toHexString(Float.floatToRawIntBits(e.getYRot())));
		v.put("pitch", Integer.toHexString(Float.floatToRawIntBits(e.getXRot())));
		v.put("on_ground", e.onGround());
		v.put("bb_width", Integer.toHexString(Float.floatToRawIntBits(e.getBbWidth())));
		v.put("bb_height", Integer.toHexString(Float.floatToRawIntBits(e.getBbHeight())));
		AABB bb = e.getBoundingBox();
		v.put("bounds", Arrays.asList(bits(bb.minX), bits(bb.minY), bits(bb.minZ), bits(bb.maxX), bits(bb.maxY),
				bits(bb.maxZ)));
		if (e instanceof LivingEntity living) {
			v.put("movement_speed", bits(living.getAttributeValue(Attributes.MOVEMENT_SPEED)));
			if (living.getAttribute(Attributes.JUMP_STRENGTH) != null) {
				v.put("jump_strength", bits(living.getAttributeValue(Attributes.JUMP_STRENGTH)));
			}
			if (living.getAttribute(Attributes.STEP_HEIGHT) != null) {
				v.put("step_height", bits(living.getAttributeValue(Attributes.STEP_HEIGHT)));
			}
			v.put("health", Integer.toHexString(Float.floatToRawIntBits(living.getHealth())));
			walkAnimation(living, v);
		}
		syncedData(e, v);
		return v;
	}

	/**
	 * The walk animation of a living vehicle (some mounts move their seat with it), as raw
	 * float bits. Read by name so a renamed field only drops the entry.
	 */
	private static void walkAnimation(LivingEntity living, Map<String, Object> v) {
		try {
			Object walk = LivingEntity.class.getField("walkAnimation").get(living);
			float position = (Float) walk.getClass().getMethod("position").invoke(walk);
			float speed = (Float) walk.getClass().getMethod("speed").invoke(walk);
			v.put("walk_position", Integer.toHexString(Float.floatToRawIntBits(position)));
			v.put("walk_speed", Integer.toHexString(Float.floatToRawIntBits(speed)));
		} catch (ReflectiveOperationException | RuntimeException ignored) {
			// Not recorded.
		}
	}

	/** The vehicle's synced entity data that differs from the defaults, as text by id. */
	private static void syncedData(Entity e, Map<String, Object> v) {
		try {
			Object data = e.getEntityData();
			Object values = data.getClass().getMethod("getNonDefaultValues").invoke(data);
			if (!(values instanceof List<?> list)) {
				return;
			}
			Map<String, Object> out = new LinkedHashMap<>();
			for (Object value : list) {
				int id = (Integer) value.getClass().getMethod("id").invoke(value);
				Object inner = value.getClass().getMethod("value").invoke(value);
				out.put(Integer.toString(id), String.valueOf(inner));
			}
			v.put("data", out);
		} catch (ReflectiveOperationException | RuntimeException ignored) {
			// Not recorded.
		}
	}

	/** The vehicle state with its id and type, for traces of a rider. */
	private static Map<String, Object> riddenState(Entity e) {
		Map<String, Object> v = vehicleState(e);
		v.put("id", e.getId());
		v.put("type", BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).toString());
		// What the mob says about its own jump (horses and camels), looked up by name so a
		// different spelling cannot break the build.
		for (String method : new String[] {"canJump", "getJumpCooldown"}) {
			try {
				Object value = e.getClass().getMethod(method).invoke(e);
				v.put(method, value);
			} catch (ReflectiveOperationException | RuntimeException ignored) {
				// the mob has no such method
			}
		}
		return v;
	}

	private boolean removeStrayClientEntities(Minecraft mc) {
		boolean removed = false;
		List<Entity> all = new ArrayList<>();
		for (Entity entity : mc.level.entitiesForRendering()) {
			all.add(entity);
		}
		// Removing a vehicle also drops its riders from the map, so iterate over a copy.
		for (Entity entity : all) {
			if (!(entity instanceof net.minecraft.world.entity.player.Player) && !targets.contains(entity)
					&& entity != mounted) {
				mc.level.removeEntity(entity.getId(), Entity.RemovalReason.DISCARDED);
				removed = true;
			}
		}
		return removed;
	}

	private void removeTargets(Minecraft mc) {
		for (Entity entity : targets) {
			mc.level.removeEntity(entity.getId(), Entity.RemovalReason.DISCARDED);
		}
		targets.clear();
	}

	private void pinRotation(Minecraft mc) {
		if (freeLook) {
			return;
		}
		mc.player.setYRot(yaw);
		mc.player.setXRot(pitch);
		mc.player.yRotO = yaw;
		mc.player.xRotO = pitch;
	}

	private void releaseKeys(Minecraft mc) {
		if (current != null) {
			KeyMapping.releaseAll();
			current = null;
		}
	}

	private Packet<?> recipesPacket;

	/** The recipe update the server sent at login, encoded later when the registries exist. */
	public void recipes(Packet<?> packet) {
		recipesPacket = packet;
	}

	/** The chunk and light update packets of the probed column, in the order the client handled them. */
	private final List<Map<String, Object>> lightWire = new ArrayList<>();

	public void lightPacket(String name, int chunkX, int chunkZ, Packet<?> packet) {
		if (scenario == null || !Minecraft.getInstance().isSameThread() || !lightChunk(chunkX, chunkZ)) {
			return;
		}
		Map<String, Object> p = new LinkedHashMap<>();
		p.put("type", name);
		p.put("wire", packetWire(packet));
		lightWire.add(p);
	}

	/** The probed column, and every column of a light box with its eight neighbours. */
	private boolean lightChunk(int chunkX, int chunkZ) {
		if (scenario.lightProbe.length > 0 && chunkX == scenario.lightProbe[0][0] >> 4
				&& chunkZ == scenario.lightProbe[0][2] >> 4) {
			return true;
		}
		for (int[] box : scenario.lightBoxes) {
			if (chunkX >= (box[0] >> 4) - 1 && chunkX <= (box[3] >> 4) + 1
					&& chunkZ >= (box[2] >> 4) - 1 && chunkZ <= (box[5] >> 4) + 1) {
				return true;
			}
		}
		return false;
	}

	/** Every light box, cells in y, z, x order: one hex digit of light per cell and the state ids. */
	private List<Map<String, Object>> boxedLight(Minecraft mc) {
		List<Map<String, Object>> out = new ArrayList<>();
		BlockPos.MutableBlockPos pos = new BlockPos.MutableBlockPos();
		for (int[] box : scenario.lightBoxes) {
			StringBuilder sky = new StringBuilder();
			StringBuilder block = new StringBuilder();
			List<Integer> states = new ArrayList<>();
			for (int y = box[1]; y <= box[4]; y++) {
				for (int z = box[2]; z <= box[5]; z++) {
					for (int x = box[0]; x <= box[3]; x++) {
						pos.set(x, y, z);
						sky.append(Character.forDigit(mc.level.getBrightness(LightLayer.SKY, pos), 16));
						block.append(Character.forDigit(mc.level.getBrightness(LightLayer.BLOCK, pos), 16));
						states.add(Block.getId(mc.level.getBlockState(pos)));
					}
				}
			}
			Map<String, Object> entry = new LinkedHashMap<>();
			entry.put("box", box);
			entry.put("sky", sky.toString());
			entry.put("block", block.toString());
			entry.put("states", states);
			out.add(entry);
		}
		return out;
	}

	private List<List<Integer>> probedLight(Minecraft mc) {
		List<List<Integer>> out = new ArrayList<>();
		for (int[] at : scenario.lightProbe) {
			BlockPos pos = new BlockPos(at[0], at[1], at[2]);
			out.add(List.of(mc.level.getBrightness(LightLayer.SKY, pos), mc.level.getBrightness(LightLayer.BLOCK, pos)));
		}
		return out;
	}

	/** A container packet the client handled; recorded in order with the packets it sent. */
	public void received(String name, Packet<?> packet) {
		Minecraft mc = Minecraft.getInstance();
		if (!capturing || !mc.isSameThread() || mc.player == null) {
			return;
		}
		Map<String, Object> p = new LinkedHashMap<>();
		p.put("type", "recv_" + name);
		p.put("wire", packetWire(packet));
		packets.add(p);
	}

	/** An entity move, teleport or head packet the client handled, in order with the ticks. */
	public void receivedEntity(String name, Packet<?> packet) {
		Minecraft mc = Minecraft.getInstance();
		if (!capturing || !mc.isSameThread() || mc.player == null) {
			return;
		}
		Map<String, Object> p = new LinkedHashMap<>();
		p.put("type", "recv_" + name);
		p.put("class", packet.getClass().getSimpleName());
		try {
			p.put("wire", packetWire(packet));
		} catch (RuntimeException e) {
			p.put("wire_error", String.valueOf(e.getMessage()));
		}
		packets.add(p);
	}

	public void sent(Packet<?> packet) {
		if (!capturing) {
			return;
		}
		Map<String, Object> p = new LinkedHashMap<>();
		if (packet instanceof ServerboundMovePlayerPacket) {
			ServerboundMovePlayerPacket move = (ServerboundMovePlayerPacket) packet;
			boolean position = move.hasPosition();
			boolean look = move.hasRotation();
			p.put("type", position && look ? "position_look" : position ? "position" : look ? "look" : "ground");
			if (position) {
				p.put("x", bits(move.getX(0.0)));
				p.put("y", bits(move.getY(0.0)));
				p.put("z", bits(move.getZ(0.0)));
			}
			if (look) {
				p.put("yaw", Integer.toHexString(Float.floatToRawIntBits(move.getYRot(0.0F))));
				p.put("pitch", Integer.toHexString(Float.floatToRawIntBits(move.getXRot(0.0F))));
			}
			p.put("on_ground", move.isOnGround());
			p.put("horizontal_collision", move.horizontalCollision());
		} else if (packet instanceof ServerboundPlayerInputPacket) {
			p.put("type", "input");
			p.put("bits", inputBits(((ServerboundPlayerInputPacket) packet).input()));
		} else if (packet instanceof ServerboundPlayerCommandPacket) {
			p.put("type", "action");
			ServerboundPlayerCommandPacket command = (ServerboundPlayerCommandPacket) packet;
			p.put("action", command.getAction().name());
			if (command.getAction() == ServerboundPlayerCommandPacket.Action.START_RIDING_JUMP) {
				p.put("jump", command.getData());
			}
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundPlayerActionPacket) {
			ServerboundPlayerActionPacket action = (ServerboundPlayerActionPacket) packet;
			p.put("type", "dig");
			p.put("action", action.getAction().name());
			BlockPos pos = action.getPos();
			p.put("pos", Arrays.asList(pos.getX(), pos.getY(), pos.getZ()));
			p.put("face", action.getDirection().get3DDataValue());
			p.put("sequence", action.getSequence());
			interactionSequence = Math.max(interactionSequence, action.getSequence());
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundUseItemOnPacket) {
			ServerboundUseItemOnPacket use = (ServerboundUseItemOnPacket) packet;
			p.put("type", "use_item");
			BlockPos at = use.getHitResult().getBlockPos();
			p.put("pos", Arrays.asList(at.getX(), at.getY(), at.getZ()));
			p.put("face", use.getHitResult().getDirection().get3DDataValue());
			interactionSequence = Math.max(interactionSequence, use.getSequence());
			if (scenario.wire) {
				p.put("wire", packetWire(use));
			}
		} else if (packet instanceof ServerboundUseItemPacket) {
			p.put("type", "use");
			interactionSequence = Math.max(interactionSequence, ((ServerboundUseItemPacket) packet).getSequence());
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundInteractPacket) {
			p.put("type", "use_entity");
			p.put("sneak", ((ServerboundInteractPacket) packet).isUsingSecondaryAction());
			if (scenario.combat) {
				p.put("wire", packetWire(packet));
			}
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundContainerClickPacket) {
			p.put("type", "click_window");
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundSelectBundleItemPacket) {
			p.put("type", "select_bundle_item");
			p.put("wire", packetWire(packet));
		} else if (packet instanceof ServerboundSelectTradePacket) {
			p.put("type", "select_trade");
			p.put("wire", packetWire(packet));
		} else if (packet instanceof ServerboundContainerButtonClickPacket) {
			p.put("type", "container_button");
			p.put("wire", packetWire(packet));
		} else if (packet instanceof ServerboundContainerClosePacket) {
			p.put("type", "close_window");
			p.put("window", ((ServerboundContainerClosePacket) packet).getContainerId());
		} else if (packet instanceof ServerboundSetCreativeModeSlotPacket) {
			p.put("type", "creative_action");
			p.put("slot", (int) ((ServerboundSetCreativeModeSlotPacket) packet).slotNum());
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundClientCommandPacket) {
			p.put("type", "client_status");
			p.put("mode", ((ServerboundClientCommandPacket) packet).getAction().name());
		} else if (packet instanceof ServerboundSetCarriedItemPacket) {
			p.put("type", "held_item");
			p.put("slot", ((ServerboundSetCarriedItemPacket) packet).getSlot());
		} else if (packet instanceof ServerboundPlayerAbilitiesPacket) {
			p.put("type", "abilities");
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundMoveVehiclePacket) {
			p.put("type", "steer");
			p.put("wire", packetWire(packet));
		} else if (packet instanceof ServerboundPaddleBoatPacket) {
			p.put("type", "paddle");
			p.put("wire", packetWire(packet));
		} else if (packet instanceof ServerboundSwingPacket) {
			p.put("type", "swing");
			p.put("hand", ((ServerboundSwingPacket) packet).getHand().name());
		} else if (packet.getClass().getSimpleName().equals("ServerboundPlaceRecipePacket")) {
			p.put("type", "place_recipe");
			try {
				p.put("wire", packetWire(packet));
			} catch (RuntimeException e) {
				p.put("wire_error", String.valueOf(e.getMessage()));
			}
		} else if (packet.getClass().getSimpleName().equals("ServerboundRecipeBookChangeSettingsPacket")) {
			p.put("type", "recipe_settings");
			try {
				p.put("wire", packetWire(packet));
			} catch (RuntimeException e) {
				p.put("wire_error", String.valueOf(e.getMessage()));
			}
		} else if (packet.getClass().getSimpleName().equals("ServerboundRecipeBookSeenRecipePacket")) {
			p.put("type", "recipe_seen");
			try {
				p.put("wire", packetWire(packet));
			} catch (RuntimeException e) {
				p.put("wire_error", String.valueOf(e.getMessage()));
			}
		} else if (packet.getClass().getSimpleName().equals("ServerboundChangeGameModePacket")
				|| packet.getClass().getSimpleName().equals("ServerboundChatCommandPacket")
				|| packet.getClass().getSimpleName().equals("ServerboundTeleportToEntityPacket")) {
			p.put("type", "other");
			p.put("class", packet.getClass().getSimpleName());
			p.put("wire", packetWire(packet));
		} else if ((scenario.combat || scenario.allPackets) && packet.getClass().getName().contains(".Serverbound")) {
			p.put("type", "other");
			p.put("class", packet.getClass().getSimpleName());
		} else {
			return;
		}
		packets.add(p);
	}

	private Vec3 motionBefore;

	public void beforeMotion() {
		Minecraft mc = Minecraft.getInstance();
		// Packets handled between two ticks count too: they show up in the next tick's entry.
		if ((capturing || phase == Phase.RUN) && mc.isSameThread() && mc.player != null) {
			motionBefore = mc.player.getDeltaMovement();
		}
	}

	public void afterMotion() {
		Minecraft mc = Minecraft.getInstance();
		if (motionBefore != null && mc.isSameThread() && mc.player != null) {
			Vec3 now = mc.player.getDeltaMovement();
			if (!now.equals(motionBefore)) {
				motionAfterPacket = now;
			}
			motionBefore = null;
		}
	}

	private void combatState(Minecraft mc, Map<String, Object> state) {
		LocalPlayer p = mc.player;
		state.put("attack_speed", bits(p.getAttributeValue(Attributes.ATTACK_SPEED)));
		state.put("using", p.isUsingItem());
		state.put("use_ticks", p.getTicksUsingItem());
		state.put("blocking", p.isBlocking());
		state.put("cooldown", p.getCooldowns().isOnCooldown(p.getMainHandItem())
				|| p.getCooldowns().isOnCooldown(p.getOffhandItem()));
		state.put("health", Integer.toHexString(Float.floatToRawIntBits(p.getHealth())));
		if (p.isUsingItem()) {
			state.put("use_hand", p.getUsedItemHand().name());
		}
		Entity picked = mc.crosshairPickEntity;
		if (picked != null) {
			state.put("crosshair_entity", picked.getId());
		}
		if (motionAfterPacket != null) {
			state.put("motion_after_packet", Arrays.asList(bits(motionAfterPacket.x), bits(motionAfterPacket.y),
					bits(motionAfterPacket.z)));
			motionAfterPacket = null;
		}
		if (!serverMobs.isEmpty()) {
			List<Map<String, Object>> mobs = new ArrayList<>();
			for (Entity entity : serverMobs) {
				Map<String, Object> m = new LinkedHashMap<>();
				m.put("id", entity.getId());
				if (entity instanceof LivingEntity living) {
					m.put("health", Integer.toHexString(Float.floatToRawIntBits(living.getHealth())));
				}
				m.put("on_client", mc.level.getEntity(entity.getId()) != null);
				mobs.add(m);
			}
			state.put("server_mobs", mobs);
		}
	}

	private static int inputBits(net.minecraft.world.entity.player.Input input) {
		if (input == null) {
			return 0;
		}
		int bits = 0;
		if (input.forward()) bits |= 1;
		if (input.backward()) bits |= 2;
		if (input.left()) bits |= 4;
		if (input.right()) bits |= 8;
		if (input.jump()) bits |= 16;
		if (input.shift()) bits |= 32;
		if (input.sprint()) bits |= 64;
		return bits;
	}

	private static List<Map<String, Object>> effectsState(LocalPlayer p) {
		List<Map<String, Object>> out = new ArrayList<>();
		for (MobEffectInstance effect : p.getActiveEffects()) {
			Map<String, Object> e = new LinkedHashMap<>();
			e.put("id", BuiltInRegistries.MOB_EFFECT.getKey(effect.getEffect().value()).toString());
			e.put("amplifier", effect.getAmplifier());
			e.put("duration", effect.getDuration());
			out.add(e);
		}
		return out;
	}

	private static Map<String, Object> attributesState(LocalPlayer p, boolean sprint) {
		Map<String, Object> out = new LinkedHashMap<>();
		Holder<Attribute>[] watched = new Holder[] {Attributes.MOVEMENT_SPEED, Attributes.MAX_HEALTH,
				Attributes.BLOCK_BREAK_SPEED, Attributes.MINING_EFFICIENCY, Attributes.SUBMERGED_MINING_SPEED};
		for (Holder<Attribute> attribute : watched) {
			AttributeInstance instance = p.getAttribute(attribute);
			Map<String, Object> a = new LinkedHashMap<>();
			a.put("base", bits(instance.getBaseValue()));
			a.put("value", bits(instance.getValue()));
			List<Map<String, Object>> modifiers = new ArrayList<>();
			for (AttributeModifier modifier : instance.getModifiers()) {
				Map<String, Object> m = new LinkedHashMap<>();
				m.put("id", modifier.id().toString());
				m.put("amount", bits(modifier.amount()));
				m.put("operation", modifier.operation().toString());
				modifiers.add(m);
			}
			a.put("modifiers", modifiers);
			String key = attribute == Attributes.MAX_HEALTH ? "max_health"
					: attribute == Attributes.BLOCK_BREAK_SPEED ? "block_break_speed"
					: attribute == Attributes.MINING_EFFICIENCY ? "mining_efficiency"
					: attribute == Attributes.SUBMERGED_MINING_SPEED ? "submerged_mining_speed"
					: "movement_speed";
			out.put(key, a);
		}
		out.put("max_health_float", Integer.toHexString(Float.floatToRawIntBits(p.getMaxHealth())));
		return out;
	}

	private static Map<String, Object> abilitiesState(LocalPlayer p) {
		Abilities abilities = p.getAbilities();
		Map<String, Object> a = new LinkedHashMap<>();
		a.put("flying", abilities.flying);
		a.put("allow_flying", abilities.mayfly);
		a.put("invulnerable", abilities.invulnerable);
		a.put("creative_mode", abilities.instabuild);
		a.put("fly_speed", Integer.toHexString(Float.floatToRawIntBits(abilities.getFlyingSpeed())));
		a.put("walk_speed", Integer.toHexString(Float.floatToRawIntBits(abilities.getWalkingSpeed())));
		return a;
	}

	/** A float field of the camera: its eye height eases toward the player's pose each tick. */
	private static float cameraFloat(Camera camera, String name) {
		try {
			Field field = Camera.class.getDeclaredField(name);
			field.setAccessible(true);
			return field.getFloat(camera);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("camera has no float field " + name, e);
		}
	}

	/** The camera's position as raw double bits: x, y, z. */
	private static List<String> cameraPosition(Camera camera) {
		try {
			Field field = Camera.class.getDeclaredField("position");
			field.setAccessible(true);
			Vec3 at = (Vec3) field.get(camera);
			return Arrays.asList(bits(at.x), bits(at.y), bits(at.z));
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("camera has no position field", e);
		}
	}

	private Map<String, Object> snapshot(LocalPlayer p, int tick) {
		Map<String, Object> s = new LinkedHashMap<>();
		Vec3 motion = p.getDeltaMovement();
		s.put("tick", tick);
		s.put("x", bits(p.getX()));
		s.put("y", bits(p.getY()));
		s.put("z", bits(p.getZ()));
		s.put("motion_x", bits(motion.x));
		s.put("motion_y", bits(motion.y));
		s.put("motion_z", bits(motion.z));
		s.put("yaw", Integer.toHexString(Float.floatToRawIntBits(p.getYRot())));
		s.put("pitch", Integer.toHexString(Float.floatToRawIntBits(p.getXRot())));
		s.put("on_ground", p.onGround());
		s.put("sprinting", p.isSprinting());
		s.put("sneaking", p.isShiftKeyDown());
		s.put("collided_horizontally", p.horizontalCollision);
		Pose pose = p.getPose();
		s.put("pose", pose.name());
		s.put("speed", bits(p.getAttributeValue(Attributes.MOVEMENT_SPEED)));
		s.put("eye_height", Integer.toHexString(Float.floatToRawIntBits(p.getEyeHeight())));
		s.put("bb_width", Integer.toHexString(Float.floatToRawIntBits(p.getBbWidth())));
		s.put("bb_height", Integer.toHexString(Float.floatToRawIntBits(p.getBbHeight())));
		s.put("input", inputBits(p.input.keyPresses));
		s.put("attack_progress", Integer.toHexString(Float.floatToRawIntBits(p.getAttackStrengthScale(0.5F))));
		s.put("frozen", p.getTicksFrozen());
		if (scenario.attrs) {
			if (motionHead != null) {
				s.put("motion_head", Arrays.asList(bits(motionHead.x), bits(motionHead.y), bits(motionHead.z)));
			}
			Map<String, Object> attrs = new LinkedHashMap<>();
			attrs.put("gravity", bits(p.getAttributeValue(Attributes.GRAVITY)));
			attrs.put("jump_strength", bits(p.getAttributeValue(Attributes.JUMP_STRENGTH)));
			attrs.put("step_height", bits(p.getAttributeValue(Attributes.STEP_HEIGHT)));
			attrs.put("scale", bits(p.getAttributeValue(Attributes.SCALE)));
			attrs.put("safe_fall_distance", bits(p.getAttributeValue(Attributes.SAFE_FALL_DISTANCE)));
			attrs.put("sneaking_speed", bits(p.getAttributeValue(Attributes.SNEAKING_SPEED)));
			s.put("attrs", attrs);
		}
		s.put("creative_mode", p.getAbilities().instabuild);
		s.put("game_mode", Minecraft.getInstance().gameMode.getPlayerMode().name());
		MultiPlayerGameModeAccessor digging = (MultiPlayerGameModeAccessor) Minecraft.getInstance().gameMode;
		s.put("destroying", digging.makoBreaking());
		s.put("destroy_progress", Integer.toHexString(Float.floatToRawIntBits(digging.makoProgress())));
		s.put("destroy_delay", digging.makoCooldown());
		BlockPos destroyPos = digging.makoBreakingPos();
		if (destroyPos != null) {
			s.put("destroy_pos", Arrays.asList(destroyPos.getX(), destroyPos.getY(), destroyPos.getZ()));
		}
		if (scenario.hurt) {
			s.put("hurt_time", p.hurtTime);
			s.put("hurt_duration", p.hurtDuration);
			s.put("hurt_dir", Integer.toHexString(Float.floatToRawIntBits(p.getHurtDir())));
			s.put("hurt_health", Integer.toHexString(Float.floatToRawIntBits(p.getHealth())));
		}
		if (scenario.hand) {
			s.put("hand", handState(p));
		}
		if (scenario.particles) {
			s.put("particles", String.valueOf(Minecraft.getInstance().particleEngine.countParticles()));
		}
		if (scenario.elytra || scenario.riptide || scenario.flight) {
			s.put("fall_flying", p.isFallFlying());
			s.put("spin_attack", p.isAutoSpinAttack());
			s.put("wet", p.isInWaterOrRain());
			Minecraft client = Minecraft.getInstance();
			s.put("rockets", client.level.getEntities((Entity) null, p.getBoundingBox().inflate(8.0),
					e -> e.getType() == EntityType.FIREWORK_ROCKET).size());
		}
		if (scenario.flight) {
			s.put("flying", p.getAbilities().flying);
			s.put("fly_speed", Integer.toHexString(Float.floatToRawIntBits(p.getAbilities().getFlyingSpeed())));
		}
		if (scenario.swimAmounts) {
			Minecraft client = Minecraft.getInstance();
			List<Map<String, Object>> others = new ArrayList<>();
			for (Entity e : client.level.getEntities((Entity) null, p.getBoundingBox().inflate(48.0),
					other -> other instanceof LivingEntity && other != p)) {
				LivingEntity living = (LivingEntity) e;
				Map<String, Object> m = new LinkedHashMap<>();
				m.put("id", living.getId());
				m.put("pose", living.getPose().name());
				m.put("in_water", living.isInWater());
				m.put("swim_amount", Integer.toHexString(Float.floatToRawIntBits(living.getSwimAmount(1.0F))));
				m.put("swim_amount_old", Integer.toHexString(Float.floatToRawIntBits(living.getSwimAmount(0.0F))));
				m.put("bb_height", Integer.toHexString(Float.floatToRawIntBits(living.getBbHeight())));
				m.put("eye_height", Integer.toHexString(Float.floatToRawIntBits(living.getEyeHeight())));
				others.add(m);
			}
			s.put("others", others);
		}
		if (scenario.entityState) {
			s.put("entity_state", entityStates(Minecraft.getInstance(), p));
		}
		if (!scenario.probeLids.isEmpty()) {
			s.put("lids", lidStates(Minecraft.getInstance()));
		}
		if (scenario.tabState) {
			s.put("tab_state", tabState(Minecraft.getInstance()));
		}
		if (scenario.remoteMotion) {
			Minecraft client = Minecraft.getInstance();
			List<Map<String, Object>> remote = new ArrayList<>();
			for (Entity e : client.level.getEntities((Entity) null, p.getBoundingBox().inflate(48.0),
					other -> other != p)) {
				Map<String, Object> m = new LinkedHashMap<>();
				m.put("id", e.getId());
				m.put("type", BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).toString());
				m.put("x", bits(e.getX()));
				m.put("y", bits(e.getY()));
				m.put("z", bits(e.getZ()));
				m.put("xo", bits(e.xo));
				m.put("yo", bits(e.yo));
				m.put("zo", bits(e.zo));
				m.put("yaw", Integer.toHexString(Float.floatToRawIntBits(e.getYRot())));
				m.put("yaw_o", Integer.toHexString(Float.floatToRawIntBits(e.yRotO)));
				m.put("pitch", Integer.toHexString(Float.floatToRawIntBits(e.getXRot())));
				m.put("pitch_o", Integer.toHexString(Float.floatToRawIntBits(e.xRotO)));
				if (e instanceof LivingEntity living) {
					m.put("head", Integer.toHexString(Float.floatToRawIntBits(living.yHeadRot)));
					m.put("head_o", Integer.toHexString(Float.floatToRawIntBits(living.yHeadRotO)));
					m.put("body", Integer.toHexString(Float.floatToRawIntBits(living.yBodyRot)));
					m.put("body_o", Integer.toHexString(Float.floatToRawIntBits(living.yBodyRotO)));
				}
				remote.add(m);
			}
			s.put("remote", remote);
		}
		if (scenario.cameraEye) {
			Camera camera = Minecraft.getInstance().gameRenderer.getMainCamera();
			s.put("camera_eye_height", Integer.toHexString(Float.floatToRawIntBits(cameraFloat(camera, "eyeHeight"))));
			s.put("camera_eye_height_old", Integer.toHexString(Float.floatToRawIntBits(cameraFloat(camera, "eyeHeightOld"))));
		}
		if (scenario.cameraPos) {
			Camera camera = Minecraft.getInstance().gameRenderer.getMainCamera();
			s.put("camera_pos", cameraPosition(camera));
			s.put("camera_yaw", Integer.toHexString(Float.floatToRawIntBits(cameraFloat(camera, "yRot"))));
			s.put("camera_pitch", Integer.toHexString(Float.floatToRawIntBits(cameraFloat(camera, "xRot"))));
			s.put("camera_type", Minecraft.getInstance().options.getCameraType().name());
		}
		if (scenario.fall) {
			s.put("fall_distance", Long.toHexString(Double.doubleToRawLongBits(p.fallDistance)));
			s.put("health", p.getHealth());
		}
		return s;
	}

	/** The lid openness the client's block entity reports at partial tick 0 and 1, by reflection on its public getter. */
	private List<Map<String, Object>> lidStates(Minecraft mc) {
		List<Map<String, Object>> out = new ArrayList<>();
		for (int[] at : scenario.probeLids) {
			Map<String, Object> m = new LinkedHashMap<>();
			m.put("pos", at);
			net.minecraft.world.level.block.entity.BlockEntity entity =
					mc.level.getBlockEntity(new net.minecraft.core.BlockPos(at[0], at[1], at[2]));
			if (entity == null) {
				m.put("class", "none");
				out.add(m);
				continue;
			}
			m.put("class", entity.getClass().getSimpleName());
			for (String name : new String[] {"getOpenNess", "getProgress"}) {
				try {
					Method getter = entity.getClass().getMethod(name, float.class);
					m.put("getter", name);
					m.put("open_0", Integer.toHexString(Float.floatToRawIntBits((Float) getter.invoke(entity, 0.0F))));
					m.put("open_1", Integer.toHexString(Float.floatToRawIntBits((Float) getter.invoke(entity, 1.0F))));
					break;
				} catch (ReflectiveOperationException e) {
					// try the next name
				}
			}
			out.add(m);
		}
		return out;
	}

	/** Calls a no-argument method by name, or returns null when it is not there. */
	private static Object reflect(Object target, String name) {
		if (target == null) {
			return null;
		}
		for (Method m : target.getClass().getMethods()) {
			if (m.getName().equals(name) && m.getParameterCount() == 0) {
				try {
					m.setAccessible(true);
					return m.invoke(target);
				} catch (ReflectiveOperationException | RuntimeException e) {
					return null;
				}
			}
		}
		return null;
	}

	private static String textOf(Object component) {
		return component instanceof Component c ? c.getString() : null;
	}

	/** The player list the way the tab overlay shows it, and every entry the client holds. */
	private Map<String, Object> tabState(Minecraft mc) {
		Map<String, Object> out = new LinkedHashMap<>();
		var connection = mc.getConnection();
		if (connection == null) {
			return out;
		}
		java.util.Collection<net.minecraft.client.multiplayer.PlayerInfo> all = connection.getOnlinePlayers();
		java.util.Collection<net.minecraft.client.multiplayer.PlayerInfo> listed = connection.getListedOnlinePlayers();
		Object overlay = mc.gui.getTabList();
		List<net.minecraft.client.multiplayer.PlayerInfo> shown = null;
		for (Method m : overlay.getClass().getDeclaredMethods()) {
			if (m.getParameterCount() == 0 && List.class.isAssignableFrom(m.getReturnType())
					&& m.getName().toLowerCase().contains("playerinfo")) {
				try {
					m.setAccessible(true);
					@SuppressWarnings("unchecked")
					List<net.minecraft.client.multiplayer.PlayerInfo> got =
							(List<net.minecraft.client.multiplayer.PlayerInfo>) m.invoke(overlay);
					shown = got;
				} catch (ReflectiveOperationException | RuntimeException e) {
					out.put("order_error", String.valueOf(e));
				}
			}
		}
		List<Map<String, Object>> order = new ArrayList<>();
		if (shown != null) {
			for (net.minecraft.client.multiplayer.PlayerInfo info : shown) {
				order.add(tabEntry(overlay, info, listed.contains(info)));
			}
		}
		out.put("order", shown == null ? null : order);
		List<net.minecraft.client.multiplayer.PlayerInfo> sorted = new ArrayList<>(all);
		sorted.sort(java.util.Comparator.comparing(i -> String.valueOf(reflect(reflect(i, "getProfile"), "name"))));
		List<Map<String, Object>> every = new ArrayList<>();
		for (net.minecraft.client.multiplayer.PlayerInfo info : sorted) {
			every.add(tabEntry(overlay, info, listed.contains(info)));
		}
		out.put("all", every);
		return out;
	}

	private Map<String, Object> tabEntry(Object overlay, net.minecraft.client.multiplayer.PlayerInfo info, boolean listed) {
		Map<String, Object> m = new LinkedHashMap<>();
		Object profile = reflect(info, "getProfile");
		m.put("name", reflect(profile, "name"));
		m.put("uuid", String.valueOf(reflect(profile, "id")));
		m.put("listed", listed);
		m.put("mode", String.valueOf(reflect(info, "getGameMode")));
		m.put("latency", reflect(info, "getLatency"));
		m.put("hat", reflect(info, "showHat"));
		m.put("list_order", reflect(info, "getTabListOrder"));
		m.put("display_name", textOf(reflect(info, "getTabListDisplayName")));
		for (Method method : overlay.getClass().getMethods()) {
			if (method.getName().equals("getNameForDisplay") && method.getParameterCount() == 1) {
				try {
					m.put("shown_name", textOf(method.invoke(overlay, info)));
				} catch (ReflectiveOperationException | RuntimeException e) {
					m.put("shown_name_error", String.valueOf(e));
				}
			}
		}
		m.put("skin", String.valueOf(reflect(info, "getSkin")));
		return m;
	}

	private static final EquipmentSlot[] STATE_SLOTS = {EquipmentSlot.MAINHAND, EquipmentSlot.OFFHAND,
			EquipmentSlot.FEET, EquipmentSlot.LEGS, EquipmentSlot.CHEST, EquipmentSlot.HEAD};

	/** What the client holds for each other entity near the player, in entity id order. */
	private List<Map<String, Object>> entityStates(Minecraft mc, LocalPlayer p) {
		List<Entity> found = new ArrayList<>(mc.level.getEntities((Entity) null, p.getBoundingBox().inflate(48.0),
				other -> other != p));
		found.sort(java.util.Comparator.comparingInt(Entity::getId));
		List<Map<String, Object>> out = new ArrayList<>();
		for (Entity e : found) {
			Map<String, Object> m = new LinkedHashMap<>();
			m.put("id", e.getId());
			m.put("type", BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).toString());
			m.put("pose", e.getPose().name());
			m.put("meta", entityData(mc, e));
			m.put("pos", Arrays.asList(e.getX(), e.getY(), e.getZ()));
			m.put("size", Arrays.asList((double) e.getBbWidth(), (double) e.getBbHeight(), (double) e.getEyeHeight()));
			m.put("vehicle", e.getVehicle() == null ? null : e.getVehicle().getId());
			Map<String, Object> t = new LinkedHashMap<>();
			t.put("on_fire", e.isOnFire());
			t.put("crouching", e.isCrouching());
			t.put("sprinting", e.isSprinting());
			t.put("swimming", e.isSwimming());
			t.put("invisible", e.isInvisible());
			t.put("glowing", e.isCurrentlyGlowing());
			Component name = e.getCustomName();
			t.put("custom_name", name == null ? null : name.getString());
			t.put("name_visible", e.isCustomNameVisible());
			t.put("silent", e.isSilent());
			t.put("no_gravity", e.isNoGravity());
			t.put("air", e.getAirSupply());
			t.put("frozen", e.getTicksFrozen());
			if (e instanceof net.minecraft.world.entity.decoration.ArmorStand stand) {
				t.put("small", stand.isSmall());
				t.put("marker", stand.isMarker());
			}
			if (e instanceof net.minecraft.world.entity.decoration.ItemFrame frame) {
				ItemStack shown = frame.getItem();
				t.put("frame_item", shown.isEmpty() ? null : itemId(shown.getItem()) + "*" + shown.getCount());
				t.put("frame_rotation", frame.getRotation());
			}
			if (e instanceof LivingEntity living) {
				t.put("health", floatBits(living.getHealth()));
				t.put("baby", living.isBaby());
				Map<String, Object> worn = new LinkedHashMap<>();
				Map<String, Object> wornIds = new LinkedHashMap<>();
				for (EquipmentSlot slot : STATE_SLOTS) {
					ItemStack stack = living.getItemBySlot(slot);
					worn.put(slot.getName(), stack.isEmpty() ? null : itemId(stack.getItem()) + "*" + stack.getCount());
					wornIds.put(slot.getName(), stack.isEmpty() ? Arrays.asList(0, 0)
							: Arrays.asList(BuiltInRegistries.ITEM.getId(stack.getItem()), stack.getCount()));
				}
				t.put("equipment", worn);
				t.put("equipment_ids", wornIds);
				Map<String, Object> extra = new LinkedHashMap<>();
				for (EquipmentSlot slot : new EquipmentSlot[] {EquipmentSlot.BODY, EquipmentSlot.SADDLE}) {
					ItemStack stack = living.getItemBySlot(slot);
					extra.put(slot.getName(), stack.isEmpty() ? null : itemId(stack.getItem()) + "*" + stack.getCount());
				}
				t.put("equipment_extra", extra);
				Map<String, Object> swing = new LinkedHashMap<>();
				swing.put("swinging", living.swinging);
				swing.put("swing_time", living.swingTime);
				swing.put("arm", living.swingingArm == null ? null : living.swingingArm.name());
				swing.put("anim", floatBits(living.attackAnim));
				swing.put("anim_o", floatBits(living.oAttackAnim));
				t.put("swing", swing);
				Map<String, Object> hurt = new LinkedHashMap<>();
				hurt.put("time", living.hurtTime);
				hurt.put("duration", living.hurtDuration);
				hurt.put("death_time", living.deathTime);
				t.put("hurt", hurt);
				walkAnimation(living, t);
				t.put("body_yaw", floatBits(living.yBodyRot));
				t.put("head_yaw", floatBits(living.yHeadRot));
			}
			m.put("typed", t);
			out.add(m);
		}
		return out;
	}

	/** Every entity data entry the client holds, as the wire bytes of its own writer, with whether it is still the default. */
	private static List<Map<String, Object>> entityData(Minecraft mc, Entity e) {
		List<Map<String, Object>> out = new ArrayList<>();
		java.util.Set<Integer> changed = new java.util.HashSet<>();
		List<net.minecraft.network.syncher.SynchedEntityData.DataValue<?>> nonDefault = e.getEntityData().getNonDefaultValues();
		if (nonDefault != null) {
			for (net.minecraft.network.syncher.SynchedEntityData.DataValue<?> v : nonDefault) {
				changed.add(v.id());
			}
		}
		List<net.minecraft.network.syncher.SynchedEntityData.DataValue<?>> all = new ArrayList<>();
		try {
			// The array of entries, one per index: the public getters only list the non-default ones.
			for (Field f : net.minecraft.network.syncher.SynchedEntityData.class.getDeclaredFields()) {
				if (!f.getType().isArray()) {
					continue;
				}
				f.setAccessible(true);
				Object array = f.get(e.getEntityData());
				for (int i = 0; i < java.lang.reflect.Array.getLength(array); i++) {
					Object item = java.lang.reflect.Array.get(array, i);
					if (item == null) {
						continue;
					}
					Method value = item.getClass().getDeclaredMethod("value");
					value.setAccessible(true);
					all.add((net.minecraft.network.syncher.SynchedEntityData.DataValue<?>) value.invoke(item));
				}
			}
		} catch (ReflectiveOperationException | RuntimeException ex) {
			all.clear();
			if (nonDefault != null) {
				all.addAll(nonDefault);
			}
		}
		for (net.minecraft.network.syncher.SynchedEntityData.DataValue<?> v : all) {
			RegistryFriendlyByteBuf buf = new RegistryFriendlyByteBuf(Unpooled.buffer(), mc.level.registryAccess());
			v.write(buf);
			Map<String, Object> item = new LinkedHashMap<>();
			item.put("index", v.id());
			item.put("wire", hex(buf));
			item.put("default", !changed.contains(v.id()));
			out.add(item);
		}
		out.sort(java.util.Comparator.comparingInt(a -> (Integer) a.get("index")));
		return out;
	}

	/** A float field of an object by name, searched up its class chain and then in the objects it holds (one level); NaN when there is none. */
	private static float floatField(Object o, String name) {
		Float direct = floatFieldIn(o, name);
		if (direct != null) {
			return direct;
		}
		StringBuilder names = new StringBuilder();
		for (Class<?> c = o.getClass(); c != null; c = c.getSuperclass()) {
			for (java.lang.reflect.Field f : c.getDeclaredFields()) {
				if (java.lang.reflect.Modifier.isStatic(f.getModifiers()) || f.getType().isPrimitive()
						|| !f.getType().getName().startsWith("net.minecraft.")) {
					continue;
				}
				try {
					f.setAccessible(true);
					Object inner = f.get(o);
					if (inner == null) {
						continue;
					}
					Float found = floatFieldIn(inner, name);
					if (found != null) {
						return found;
					}
					if (inner.getClass().getSimpleName().contains("Avatar")) {
						for (Class<?> ic = inner.getClass(); ic != null; ic = ic.getSuperclass()) {
							for (java.lang.reflect.Field g : ic.getDeclaredFields()) {
								if (g.getType() == float.class) {
									names.append(inner.getClass().getSimpleName()).append('.').append(g.getName()).append(' ');
								}
							}
						}
					}
				} catch (ReflectiveOperationException | RuntimeException e) {
					// skip
				}
			}
		}
		log("no float field " + name + "; avatar floats: " + names);
		return Float.NaN;
	}

	private static Float floatFieldIn(Object o, String name) {
		for (Class<?> c = o.getClass(); c != null; c = c.getSuperclass()) {
			try {
				java.lang.reflect.Field f = c.getDeclaredField(name);
				f.setAccessible(true);
				return f.getFloat(o);
			} catch (NoSuchFieldException e) {
				// try the parent
			} catch (ReflectiveOperationException | RuntimeException e) {
				return null;
			}
		}
		return null;
	}

	/** The first-person hand: heights of both hands, the drawn items and the lagging view angles. */
	private static Map<String, Object> handState(LocalPlayer p) {
		Minecraft mc = Minecraft.getInstance();
		ItemInHandRendererAccessor hands = (ItemInHandRendererAccessor) ((GameRendererAccessor) mc.gameRenderer).makoHandRenderer();
		LocalPlayerAccessor bob = (LocalPlayerAccessor) p;
		Map<String, Object> h = new LinkedHashMap<>();
		h.put("main_o", floatBits(hands.makoMainHeightO()));
		h.put("main", floatBits(hands.makoMainHeight()));
		h.put("off_o", floatBits(hands.makoOffHeightO()));
		h.put("off", floatBits(hands.makoOffHeight()));
		ItemStack main = hands.makoMainItem();
		ItemStack off = hands.makoOffItem();
		h.put("main_item", main.isEmpty() ? null : itemId(main.getItem()) + "*" + main.getCount());
		h.put("off_item", off.isEmpty() ? null : itemId(off.getItem()) + "*" + off.getCount());
		// The walk phase and the bob amount the view bobbing reads (by name, up the class chain).
		h.put("walk_dist_o", floatBits(floatField(p, "walkDistO")));
		h.put("walk_dist", floatBits(floatField(p, "walkDist")));
		h.put("bob_o", floatBits(floatField(p, "bobO")));
		h.put("bob", floatBits(floatField(p, "bob")));
		h.put("x_bob_o", floatBits(bob.makoXBobO()));
		h.put("x_bob", floatBits(bob.makoXBob()));
		h.put("y_bob_o", floatBits(bob.makoYBobO()));
		h.put("y_bob", floatBits(bob.makoYBob()));
		ItemStack held = p.getMainHandItem();
		h.put("held_item", held.isEmpty() ? null : itemId(held.getItem()) + "*" + held.getCount());
		h.put("held_damage", held.isEmpty() ? 0 : held.getDamageValue());
		ItemStack offHeld = p.getOffhandItem();
		h.put("off_held_item", offHeld.isEmpty() ? null : itemId(offHeld.getItem()) + "*" + offHeld.getCount());
		h.put("held_fp", fingerprint(held));
		h.put("off_held_fp", fingerprint(offHeld));
		h.put("main_fp", fingerprint(main));
		h.put("off_fp", fingerprint(off));
		return h;
	}

	/** The component patch without the durability damage, to tell stacks apart the way the hand does. */
	private static String fingerprint(ItemStack stack) {
		if (stack.isEmpty()) {
			return "";
		}
		ItemStack copy = stack.copy();
		if (copy.isDamageableItem()) {
			copy.setDamageValue(0);
		}
		return copy.getComponentsPatch().toString();
	}

	private static String floatBits(float value) {
		return Integer.toHexString(Float.floatToRawIntBits(value));
	}

	private static String bits(double value) {
		return Long.toHexString(Double.doubleToRawLongBits(value));
	}

	private static String itemId(Item item) {
		return BuiltInRegistries.ITEM.getKey(item).toString();
	}

	private static String blockId(Block block) {
		return BuiltInRegistries.BLOCK.getKey(block).toString();
	}

	private void write() {
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("scenario", scenario.name);
		out.put("version", "1.21.11");
		out.put("ticks", trace);
		if (!scenario.dumpResources.isEmpty()) {
			Map<String, String> resources = new LinkedHashMap<>();
			for (String path : scenario.dumpResources) {
				try (java.io.InputStream in = Minecraft.class.getClassLoader().getResourceAsStream(path)) {
					resources.put(path, in == null ? null : new String(in.readAllBytes(), StandardCharsets.UTF_8));
				} catch (IOException e) {
					resources.put(path, null);
				}
			}
			out.put("resources", resources);
		}
		if (scenario.lightProbe.length > 0 || scenario.lightBoxes.length > 0) {
			out.put("light_wire", new ArrayList<>(lightWire));
		}
		lightWire.clear();
		List<Map<String, Object>> traffic = Capture.drainTraffic();
		if (scenario.receivedWire) {
			out.put("traffic", traffic);
		}
		writeExtra("light-states.json", scenario.dumpLightTable ? LightTableProbe.run() : null);
		writeExtra("block-sounds.json", scenario.dumpBlockSounds ? Capture.blockSounds() : null);
		writeExtra("sound-events.json", scenario.dumpBlockSounds ? Capture.soundEvents() : null);
		writeExtra("sounds-catalog.json", scenario.dumpSoundCatalog ? Capture.soundCatalog() : null);
		writeExtra("sound-devices.json", scenario.dumpSoundDevices ? soundDevices() : null);
		writeExtra("particle-types.json", scenario.dumpParticleTypes ? Capture.particleTypes() : null);
		writeExtra("data-serializer-users.json", scenario.dumpDataSerializers ? Capture.dataSerializerUsers() : null);
		writeExtra("eye-heights.json", scenario.dumpEyes ? Capture.eyeHeights() : null);
		writeExtra("registry-biomes.json", scenario.dumpBiomes ? Capture.biomeRegistry() : null);
		writeExtra("net-fixtures.json", scenario.netFixtures ? Capture.netFixtures() : null);
		writeExtra("debug-fixtures.json", scenario.debugFixtures ? DebugFixtures.all() : null);
		File file = new File(outDir, scenario.name + ".json");
		try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(out, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + file, e);
		}
		log("wrote " + file);
		writeItems();
	}

	/** The devices the Device button offers, and the line options.txt gets for each. */
	private static List<Map<String, Object>> soundDevices() {
		Minecraft mc = Minecraft.getInstance();
		List<String> devices = new ArrayList<>();
		devices.add("");
		devices.addAll(mc.getSoundManager().getAvailableSoundDevices());
		List<Map<String, Object>> out = new ArrayList<>();
		for (String device : devices) {
			mc.options.soundDevice().set(device);
			mc.options.save();
			Map<String, Object> entry = new LinkedHashMap<>();
			entry.put("device", device);
			try {
				for (String line : Files.readAllLines(new File(mc.gameDirectory, "options.txt").toPath(),
						StandardCharsets.UTF_8)) {
					if (line.startsWith("soundDevice")) {
						entry.put("line", line);
					}
				}
			} catch (IOException e) {
				throw new IllegalStateException("cannot read options.txt", e);
			}
			out.add(entry);
		}
		mc.options.soundDevice().set("");
		mc.options.save();
		return out;
	}

	private void writeExtra(String name, Object value) {
		if (value == null) {
			return;
		}
		File file = new File(outDir, name);
		try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(value, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + file, e);
		}
	}

	/** Every item in network id order with its stack limit, so replays can decode item ids. */
	private void writeItems() {
		File file = new File(outDir, "items.json");
		if (file.exists()) {
			return;
		}
		List<Map<String, Object>> list = new ArrayList<>();
		for (Item item : BuiltInRegistries.ITEM) {
			Map<String, Object> entry = new LinkedHashMap<>();
			entry.put("name", itemId(item));
			entry.put("id", BuiltInRegistries.ITEM.getId(item));
			entry.put("max", new ItemStack(item).getMaxStackSize());
			EquipmentSlot equip = Minecraft.getInstance().player.getEquipmentSlotForItem(new ItemStack(item));
			if (equip != EquipmentSlot.MAINHAND) {
				entry.put("equip", equip.getName());
			}
			list.add(entry);
		}
		try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(list, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + file, e);
		}
		// Enchantments in network id order, for decoding component hashes.
		var registry = Minecraft.getInstance().level.registryAccess().lookupOrThrow(Registries.ENCHANTMENT);
		String[] names = new String[registry.size()];
		for (Enchantment value : registry) {
			names[registry.getId(value)] = registry.getKey(value).toString();
		}
		writeCreativeTabs();
		writeBannerPatterns(outDir);
		File enchantments = new File(outDir, "enchantments.json");
		try (Writer writer = Files.newBufferedWriter(enchantments.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(names, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + enchantments, e);
		}
	}

	/** The banner pattern registry in network id order with every tag's contents in the tag's order (the loom's lists). */
	private void writeBannerPatterns(File outDir) {
		try {
			var registry = Minecraft.getInstance().level.registryAccess().lookupOrThrow(Registries.BANNER_PATTERN);
			Map<String, Object> out = new LinkedHashMap<>();
			String[] names = new String[registry.size()];
			for (var value : registry) {
				names[registry.getId(value)] = registry.getKey(value).toString();
			}
			out.put("names", names);
			Map<String, List<Integer>> tags = new LinkedHashMap<>();
			Method listTags = null;
			for (Method m : registry.getClass().getMethods()) {
				if ((m.getName().equals("listTags") || m.getName().equals("getTags")) && m.getParameterCount() == 0) {
					listTags = m;
				}
			}
			if (listTags != null) {
				@SuppressWarnings("unchecked")
				java.util.stream.Stream<Object> stream = (java.util.stream.Stream<Object>) listTags.invoke(registry);
				for (Object named : (Iterable<Object>) stream::iterator) {
					Object key = named.getClass().getMethod("key").invoke(named);
					String tag = String.valueOf(key.getClass().getMethod("location").invoke(key));
					List<Integer> ids = new ArrayList<>();
					@SuppressWarnings("unchecked")
					java.util.stream.Stream<Object> holders = (java.util.stream.Stream<Object>) named.getClass().getMethod("stream").invoke(named);
					for (Object holder : (Iterable<Object>) holders::iterator) {
						ids.add(registry.getId((net.minecraft.world.level.block.entity.BannerPattern) holder.getClass().getMethod("value").invoke(holder)));
					}
					tags.put(tag, ids);
				}
			}
			out.put("tags", tags);
			try (Writer writer = Files.newBufferedWriter(new File(outDir, "banner_patterns.json").toPath(), StandardCharsets.UTF_8)) {
				gson.toJson(out, writer);
			}
		} catch (ReflectiveOperationException | IOException e) {
			throw new IllegalStateException("cannot write the banner patterns", e);
		}
	}

	/** Every creative tab with its type, icon and the stacks it lists, as the real client builds them. */
	private void writeCreativeTabs() {
		Minecraft mc = Minecraft.getInstance();
		net.minecraft.world.item.CreativeModeTabs.tryRebuildTabContents(mc.level.enabledFeatures(), true,
				mc.level.registryAccess());
		List<Map<String, Object>> tabs = new ArrayList<>();
		for (net.minecraft.world.item.CreativeModeTab tab : net.minecraft.world.item.CreativeModeTabs.allTabs()) {
			Map<String, Object> entry = new LinkedHashMap<>();
			entry.put("name", tab.getDisplayName().getString());
			entry.put("type", tab.getType().name());
			entry.put("icon", itemId(tab.getIconItem().getItem()));
			List<String> stacks = new ArrayList<>();
			for (ItemStack stack : tab.getDisplayItems()) {
				String text = itemId(stack.getItem());
				if (stack.getCount() != 1) {
					text += "*" + stack.getCount();
				}
				if (!stack.getComponentsPatch().isEmpty()) {
					text += " " + stack.getComponentsPatch();
				}
				stacks.add(text);
			}
			entry.put("items", stacks);
			tabs.add(entry);
		}
		File file = new File(outDir, "creative_tabs.json");
		try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(tabs, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + file, e);
		}
	}

	private void fail(Minecraft mc, String reason) {
		log("FAILED " + scenario.name + ": " + reason);
		phase = Phase.DONE;
		mc.stop();
	}

	private static final int GLFW_SHIFT = 1;
	private static final int GLFW_CONTROL = 2;

	private static Field screenField(String name) {
		try {
			Field field = AbstractContainerScreen.class.getDeclaredField(name);
			field.setAccessible(true);
			return field;
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("no screen field " + name, e);
		}
	}

	/**
	 * Opens the pause menu or an options screen without a parent (Done goes back to the game). Found by
	 * name so one mapping change in a screen's package does not stop the other scenarios from building.
	 */
	private void openOptionsScreen(Minecraft mc, String which) {
		String[] names = switch (which) {
			case "pause" -> new String[] {"net.minecraft.client.gui.screens.PauseScreen"};
			case "options" -> new String[] {"net.minecraft.client.gui.screens.options.OptionsScreen"};
			case "chat_options" -> new String[] {"net.minecraft.client.gui.screens.options.ChatOptionsScreen"};
			case "language" -> new String[] {"net.minecraft.client.gui.screens.options.LanguageSelectScreen"};
			case "controls" -> new String[] {"net.minecraft.client.gui.screens.options.controls.ControlsScreen"};
			case "keybinds" -> new String[] {"net.minecraft.client.gui.screens.options.controls.KeyBindsScreen"};
			case "worlds" -> new String[] {"net.minecraft.client.gui.screens.worldselection.SelectWorldScreen"};
			default -> throw new IllegalStateException("unknown screen " + which);
		};
		try {
			Class<?> type = Class.forName(names[0]);
			Object[] candidates = {
				new Object[] {null, mc.options, mc.getLanguageManager()},
				new Object[] {null, mc.options},
				new Object[] {true},
				new Object[] {null},
			};
			for (Object candidate : candidates) {
				Object[] args = (Object[]) candidate;
				for (java.lang.reflect.Constructor<?> constructor : type.getConstructors()) {
					Class<?>[] types = constructor.getParameterTypes();
					if (types.length != args.length) {
						continue;
					}
					boolean fits = true;
					for (int i = 0; i < types.length; i++) {
						Class<?> want = types[i] == boolean.class ? Boolean.class : types[i];
						fits &= args[i] == null ? !types[i].isPrimitive() : want.isInstance(args[i]);
					}
					if (fits) {
						mc.setScreen((Screen) constructor.newInstance(args));
						log("screen " + which);
						return;
					}
				}
			}
			throw new IllegalStateException("no usable constructor on " + names[0]);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot open " + which, e);
		}
	}

	/** Copies this world's level.dat into one folder per fixture, under the fixture's name and dates. */
	private void writeWorlds(Minecraft mc, List<Scenario.WorldFixture> worlds) {
		java.nio.file.Path saves = mc.gameDirectory.toPath().resolve("saves");
		try {
			net.minecraft.nbt.CompoundTag own = net.minecraft.nbt.NbtIo.readCompressed(
				saves.resolve(WORLD).resolve("level.dat"), net.minecraft.nbt.NbtAccounter.unlimitedHeap());
			for (Scenario.WorldFixture world : worlds) {
				net.minecraft.nbt.CompoundTag tag = own.copy();
				net.minecraft.nbt.CompoundTag data = tag.getCompoundOrEmpty("Data");
				data.putString("LevelName", world.name);
				data.putLong("LastPlayed", world.played);
				data.putInt("GameType", world.mode);
				data.putBoolean("hardcore", world.hardcore);
				data.putBoolean("allowCommands", world.cheats);
				java.nio.file.Path folder = saves.resolve(world.folder);
				java.nio.file.Files.createDirectories(folder);
				net.minecraft.nbt.NbtIo.writeCompressed(tag, folder.resolve("level.dat"));
			}
		} catch (java.io.IOException e) {
			throw new IllegalStateException("cannot write the world fixtures", e);
		}
	}

	/** Keys of the display's keyboard: the window system then reports them as held, unlike after keys(). */
	private static void displayKeys(String action, List<String> names) {
		if (names.isEmpty()) {
			return;
		}
		List<String> command = new ArrayList<>(List.of("xdotool", action));
		command.addAll(names);
		try {
			int exit = new ProcessBuilder(command).inheritIO().start().waitFor();
			if (exit != 0) {
				throw new IllegalStateException(command + " ended with " + exit);
			}
		} catch (java.io.IOException e) {
			throw new IllegalStateException("cannot run xdotool", e);
		} catch (InterruptedException e) {
			Thread.currentThread().interrupt();
			throw new IllegalStateException("interrupted while pressing keys", e);
		}
	}

	/** Keys through the real keyboard handler: take its GLFW key callback, call it, put it back. */
	private void keys(Minecraft mc, List<Integer> press, List<Integer> lift) {
		try {
			Object window = mc.getWindow();
			long handle;
			try {
				handle = (Long) window.getClass().getMethod("handle").invoke(window);
			} catch (NoSuchMethodException e) {
				handle = (Long) window.getClass().getMethod("getWindow").invoke(window);
			}
			org.lwjgl.glfw.GLFWKeyCallback previous = org.lwjgl.glfw.GLFW.glfwSetKeyCallback(handle, null);
			if (previous == null) {
				throw new IllegalStateException("no key callback");
			}
			for (int key : press) {
				previous.invoke(handle, key, 0, org.lwjgl.glfw.GLFW.GLFW_PRESS, 0);
			}
			for (int key : lift) {
				previous.invoke(handle, key, 0, org.lwjgl.glfw.GLFW.GLFW_RELEASE, 0);
			}
			org.lwjgl.glfw.GLFW.glfwSetKeyCallback(handle, previous);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot press keys", e);
		}
	}

	/** Wheel and buttons through the real mouse handler, as keys() does for the keyboard. */
	private void mouse(Minecraft mc, Scenario.Ui action) {
		long handle = windowHandle(mc);
		if (action.wheel != null || action.wheelX != null) {
			org.lwjgl.glfw.GLFWScrollCallback previous = org.lwjgl.glfw.GLFW.glfwSetScrollCallback(handle, null);
			if (previous == null) {
				throw new IllegalStateException("no scroll callback");
			}
			previous.invoke(handle, action.wheelX == null ? 0.0 : action.wheelX,
					action.wheel == null ? 0.0 : action.wheel);
			org.lwjgl.glfw.GLFW.glfwSetScrollCallback(handle, previous);
		}
		if (!action.buttonsPress.isEmpty() || !action.buttonsLift.isEmpty()) {
			org.lwjgl.glfw.GLFWMouseButtonCallback previous = org.lwjgl.glfw.GLFW.glfwSetMouseButtonCallback(handle, null);
			if (previous == null) {
				throw new IllegalStateException("no mouse button callback");
			}
			for (int button : action.buttonsPress) {
				previous.invoke(handle, button, org.lwjgl.glfw.GLFW.GLFW_PRESS, 0);
			}
			for (int button : action.buttonsLift) {
				previous.invoke(handle, button, org.lwjgl.glfw.GLFW.GLFW_RELEASE, 0);
			}
			org.lwjgl.glfw.GLFW.glfwSetMouseButtonCallback(handle, previous);
		}
	}

	/**
	 * A mouse movement through the real mouse handler: take the GLFW cursor callback, call it, put
	 * it back. The first call after the mouse is grabbed only sets where the cursor is.
	 */
	private void moveMouse(Minecraft mc, double dx, double dy) {
		long handle = windowHandle(mc);
		org.lwjgl.glfw.GLFWCursorPosCallback previous = org.lwjgl.glfw.GLFW.glfwSetCursorPosCallback(handle, null);
		if (previous == null) {
			throw new IllegalStateException("no cursor callback");
		}
		freeLook = true;
		if (!mc.mouseHandler.isMouseGrabbed()) {
			mc.mouseHandler.grabMouse();
		}
		if (!mousePrimed) {
			previous.invoke(handle, mouseX, mouseY);
			mousePrimed = true;
		}
		log("mouse " + dx + " " + dy + " grabbed " + mc.mouseHandler.isMouseGrabbed() + " active " + mc.isWindowActive()
				+ " yaw " + mc.player.getYRot() + " pitch " + mc.player.getXRot());
		mouseX += dx;
		mouseY += dy;
		previous.invoke(handle, mouseX, mouseY);
		org.lwjgl.glfw.GLFW.glfwSetCursorPosCallback(handle, previous);
	}

	private double mouseX = 400.0;
	private double mouseY = 300.0;
	private boolean mousePrimed;

	private long windowHandle(Minecraft mc) {
		try {
			Object window = mc.getWindow();
			try {
				return (Long) window.getClass().getMethod("handle").invoke(window);
			} catch (NoSuchMethodException e) {
				return (Long) window.getClass().getMethod("getWindow").invoke(window);
			}
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("no window handle", e);
		}
	}

	/** Drives the real screen the way the mouse and keyboard handlers do. */
	private void ui(Minecraft mc, Scenario.Ui action) {
		if (action.window != null) {
			org.lwjgl.glfw.GLFW.glfwSetWindowSize(org.lwjgl.glfw.GLFW.glfwGetCurrentContext(), action.window[0],
					action.window[1]);
			return;
		}
		if (!action.holdKeys.isEmpty() || !action.releaseKeys.isEmpty()) {
			displayKeys("keydown", action.holdKeys);
			displayKeys("keyup", action.releaseKeys);
			return;
		}
		if ("inventory".equals(action.open)) {
			KeyMapping.click(mc.options.keyInventory.getDefaultKey());
			return;
		}
		if ("hide_gui".equals(action.open)) {
			// What F1 does.
			mc.options.hideGui = !mc.options.hideGui;
			return;
		}
		if ("advancements".equals(action.open)) {
			try {
				KeyMapping mapping = (KeyMapping) mc.options.getClass().getField("keyAdvancements").get(mc.options);
				KeyMapping.click(mapping.getDefaultKey());
			} catch (ReflectiveOperationException e) {
				throw new IllegalStateException("no advancements key", e);
			}
			return;
		}
		if ("debug".equals(action.open)) {
			keys(mc, List.of(292), List.of(292));
			return;
		}
		if (action.wheel != null || action.wheelX != null || !action.buttonsPress.isEmpty()
				|| !action.buttonsLift.isEmpty()) {
			mouse(mc, action);
			return;
		}
		if (!action.press.isEmpty() || !action.lift.isEmpty()) {
			keys(mc, action.press, action.lift);
			return;
		}
		if (action.open != null) {
			if (action.worlds != null) {
				writeWorlds(mc, action.worlds);
			}
			openOptionsScreen(mc, action.open);
			return;
		}
		Screen current = mc.screen;
		log("ui action on " + (current == null ? "no screen" : current.getClass().getName()));
		if (current == null && (action.text != null || action.key != null || action.mouse != null)) {
			log("ui action skipped: no screen is open");
			return;
		}
		if (action.text != null && current != null) {
			log("ui text " + action.text.length() + " chars on " + current.getClass().getName());
			try {
				Class<?> eventType = Class.forName("net.minecraft.client.input.CharacterEvent");
				java.lang.reflect.Constructor<?> make = null;
				for (java.lang.reflect.Constructor<?> c : eventType.getConstructors()) {
					boolean ints = c.getParameterCount() >= 1;
					for (Class<?> t : c.getParameterTypes()) {
						ints &= t == int.class;
					}
					if (ints) {
						make = c;
					}
				}
				if (make == null) {
					throw new IllegalStateException("no CharacterEvent constructor: " + java.util.Arrays.toString(eventType.getConstructors()));
				}
				java.lang.reflect.Method typed = null;
				for (java.lang.reflect.Method m : Screen.class.getMethods()) {
					if (m.getName().equals("charTyped") && m.getParameterCount() == 1) {
						typed = m;
					}
				}
				if (typed == null) {
					throw new IllegalStateException("no charTyped on Screen");
				}
				for (int i = 0; i < action.text.length(); ) {
					int cp = action.text.codePointAt(i);
					i += Character.charCount(cp);
					Object[] args = new Object[make.getParameterCount()];
					java.util.Arrays.fill(args, 0);
					args[0] = cp;
					typed.invoke(current, make.newInstance(args));
				}
			} catch (ReflectiveOperationException e) {
				throw new IllegalStateException("cannot type", e);
			}
			return;
		}
		if (action.key != null && current != null && !(current instanceof AbstractContainerScreen<?>)) {
			int mods = (action.shift ? GLFW_SHIFT : 0) | (action.ctrl ? GLFW_CONTROL : 0);
			log("ui key " + action.key + " on " + current.getClass().getName());
			current.keyPressed(new KeyEvent(action.key, 0, mods));
			return;
		}
		if (action.close != null && !(mc.screen instanceof AbstractContainerScreen<?>)) {
			mc.setScreen(null);
			return;
		}
		if (action.mouse == null && action.scroll != null && current != null
				&& !(current instanceof AbstractContainerScreen<?>)) {
			double x = action.x == null && !action.centered ? mc.getWindow().getGuiScaledWidth() / 2.0
					: (action.centered ? mc.getWindow().getGuiScaledWidth() / 2.0 : 0.0) + (action.x == null ? 0.0 : action.x);
			double y = action.y == null ? mc.getWindow().getGuiScaledHeight() / 2.0 : action.y;
			log("ui scroll " + action.scroll + " on " + current.getClass().getName());
			current.mouseScrolled(x, y, 0.0, action.scroll);
			return;
		}
		if (action.centered && current != null && action.mouse != null) {
			double x = mc.getWindow().getGuiScaledWidth() / 2.0 + (action.x == null ? 0.0 : action.x);
			double y = action.y == null ? 0.0 : action.y;
			int modifiers = (action.shift ? GLFW_SHIFT : 0) | (action.ctrl ? GLFW_CONTROL : 0);
			MouseButtonEvent event = new MouseButtonEvent(x, y, new MouseButtonInfo(action.button, modifiers));
			switch (action.mouse) {
				case "press" -> current.mouseClicked(event, false);
				case "release" -> current.mouseReleased(event);
				case "drag" -> current.mouseDragged(event, x - centeredX, y - centeredY);
				case "move" -> moveCursor(mc, x, y);
				default -> throw new IllegalStateException("unknown mouse action " + action.mouse);
			}
			centeredX = x;
			centeredY = y;
			return;
		}
		if (!(current instanceof AbstractContainerScreen<?> screen)) {
			throw new IllegalStateException("ui action without a container screen");
		}
		int modifiers = (action.shift ? GLFW_SHIFT : 0) | (action.ctrl ? GLFW_CONTROL : 0);
		try {
			if (action.mouse == null && action.scroll != null) {
				int left = screenField("leftPos").getInt(screen);
				int top = screenField("topPos").getInt(screen);
				screen.mouseScrolled(left + (action.x == null ? 1.0 : action.x), top + (action.y == null ? 1.0 : action.y),
						0.0, action.scroll);
			} else if (action.mouse != null) {
				int left = screenField("leftPos").getInt(screen);
				int top = screenField("topPos").getInt(screen);
				double x = 1.0;
				double y = 1.0;
				if (action.x != null && action.y != null) {
					x = left + action.x;
					y = top + action.y;
				} else if (action.slot != null && action.slot >= 0) {
					Slot target = screen.getMenu().slots.get(action.slot);
					x = left + target.x + 8;
					y = top + target.y + 8;
				}
				if (action.mouse.equals("move")) {
					moveCursor(mc, x, y);
					return;
				}
				MouseButtonEvent event = new MouseButtonEvent(x, y, new MouseButtonInfo(action.button, modifiers));
				switch (action.mouse) {
					case "press" -> screen.mouseClicked(event, action.doubleClick);
					case "drag" -> screen.mouseDragged(event, 0.0, 0.0);
					case "release" -> screen.mouseReleased(event);
					default -> throw new IllegalStateException("unknown mouse action " + action.mouse);
				}
			} else if (action.key != null) {
				Field hovered = screenField("hoveredSlot");
				int hover = action.hover == null ? -1 : action.hover;
				Slot under = hover < 0 ? null : screen.getMenu().slots.get(hover);
				if (action.hover == null && action.x != null && action.y != null) {
					for (Slot slot : screen.getMenu().slots) {
						if (action.x >= slot.x - 1 && action.x < slot.x + 17 && action.y >= slot.y - 1
								&& action.y < slot.y + 17) {
							under = slot;
						}
					}
				}
				hovered.set(screen, under);
				screen.keyPressed(new KeyEvent(action.key, 0, modifiers));
			} else if (action.close != null) {
				screen.keyPressed(new KeyEvent(256, 0, 0));
			}
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
	}

	private static double centeredX;
	private static double centeredY;

	/**
	 * Moves the real mouse pointer to a GUI position (the next frames hover what is there, for tooltips).
	 * The window handle accessor is looked up by name so a rename does not stop the other scenarios.
	 */
	static void moveCursor(Minecraft mc, double guiX, double guiY) {
		try {
			Object window = mc.getWindow();
			double scale = mc.getWindow().getGuiScale();
			// The pointer position the game reads each frame lives in its mouse handler (the headless
			// pointer ignores glfwSetCursorPos), so set both.
			Object handler = Minecraft.class.getField("mouseHandler").get(mc);
			Field xpos = handler.getClass().getDeclaredField("xpos");
			Field ypos = handler.getClass().getDeclaredField("ypos");
			xpos.setAccessible(true);
			ypos.setAccessible(true);
			xpos.setDouble(handler, guiX * scale);
			ypos.setDouble(handler, guiY * scale);
			try {
				long handle;
				try {
					handle = (Long) window.getClass().getMethod("handle").invoke(window);
				} catch (NoSuchMethodException e) {
					handle = (Long) window.getClass().getMethod("getWindow").invoke(window);
				}
				org.lwjgl.glfw.GLFW.glfwSetCursorPos(handle, guiX * scale, guiY * scale);
			} catch (ReflectiveOperationException ignored) {
				// the handler fields are what counts
			}
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot move the mouse", e);
		}
	}

	private void openWindow(Minecraft mc, Scenario.Window window) {
		ServerPlayer player = serverPlayer(mc);
		player.openMenu(new SimpleMenuProvider((id, inventory, ignored) -> {
			AbstractContainerMenu menu = switch (window.kind) {
				case "chest" -> new ChestMenu(chestType(window.rows), id, inventory,
						new SimpleContainer(window.rows * 9), window.rows);
				case "ender_chest" -> ChestMenu.threeRows(id, inventory, player.getEnderChestInventory());
				case "hopper" -> new HopperMenu(id, inventory);
				case "dispenser" -> new DispenserMenu(id, inventory);
				case "furnace" -> new FurnaceMenu(id, inventory);
				case "blast_furnace" -> new BlastFurnaceMenu(id, inventory);
				case "smoker" -> new SmokerMenu(id, inventory);
				case "anvil" -> new AnvilMenu(id, inventory);
				case "enchanting" -> new EnchantmentMenu(id, inventory);
				case "brewing" -> new BrewingStandMenu(id, inventory);
				case "smithing" -> new SmithingMenu(id, inventory);
				case "crafting" -> window.pos == null ? new CraftingMenu(id, inventory)
						: new CraftingMenu(id, inventory, net.minecraft.world.inventory.ContainerLevelAccess.create(
								player.level(), new BlockPos(window.pos[0], window.pos[1], window.pos[2])));
				case "loom" -> new LoomMenu(id, inventory);
				case "cartography" -> new net.minecraft.world.inventory.CartographyTableMenu(id, inventory);
				case "lectern" -> new LecternMenu(id);
				default -> throw new IllegalStateException("unknown window kind " + window.kind);
			};
			for (Scenario.Stack spec : window.items) {
				menu.getSlot(spec.slot).set(stack(spec, player.level().registryAccess()));
			}
			if (window.heldItem) {
				menu.getSlot(0).set(player.getMainHandItem().copy());
			}
			if (window.heldSlot != null) {
				menu.getSlot(window.heldSlot).set(player.getMainHandItem().copy());
			}
			if (!window.data.isEmpty()) {
				applyData(menu, window.kind, window.data);
			}
			return menu;
		}, Component.literal(window.title)));
	}

	/**
	 * Every particle the client's particle engine holds, found by reflection (no names of the engine's own
	 * containers are assumed): its class, a stable id, the name of its sprite and every numeric field of the
	 * particle classes (position, previous position, motion, age, lifetime, size, gravity, friction, ...).
	 */
	/** Particles seen in earlier ticks of this scenario: they are written again with these fields only. */
	private final Set<Integer> seenParticles = new java.util.HashSet<>();
	private static final Set<String> COMPACT_PARTICLE_FIELDS = Set.of("quadSize", "x", "y", "z", "xd", "yd", "zd",
			"age", "alpha", "rCol", "gCol", "bCol", "onGround", "removed");

	/** How long the client's own arrow has counted itself in the ground, -1 while it does not. */
	private static int groundTime(net.minecraft.world.entity.projectile.arrow.AbstractArrow arrow) {
		try {
			java.lang.reflect.Method inGround =
					net.minecraft.world.entity.projectile.arrow.AbstractArrow.class.getDeclaredMethod("isInGround");
			inGround.setAccessible(true);
			Field time = net.minecraft.world.entity.projectile.arrow.AbstractArrow.class.getDeclaredField("inGroundTime");
			time.setAccessible(true);
			return (boolean) inGround.invoke(arrow) ? time.getInt(arrow) : -1;
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
	}

	private List<Map<String, Object>> recordParticles(Minecraft mc) {
		List<Object> found = new ArrayList<>();
		Set<Object> seen = Collections.newSetFromMap(new IdentityHashMap<>());
		try {
			Field engine = Minecraft.class.getDeclaredField("particleEngine");
			engine.setAccessible(true);
			collectParticles(engine.get(mc), found, 0, seen);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
		List<Map<String, Object>> out = new ArrayList<>();
		for (Object particle : found) {
			if (out.size() >= 4000) {
				break;
			}
			Map<String, Object> entry = new LinkedHashMap<>();
			boolean again = !seenParticles.add(System.identityHashCode(particle));
			entry.put("class", particle.getClass().getName());
			entry.put("uid", System.identityHashCode(particle));
			try {
				for (Class<?> c = particle.getClass(); c != null && c.getName().startsWith("net.minecraft.client.particle."); c = c.getSuperclass()) {
					for (Field field : c.getDeclaredFields()) {
						if (java.lang.reflect.Modifier.isStatic(field.getModifiers())) {
							continue;
						}
						field.setAccessible(true);
						Class<?> type = field.getType();
						if (again && !COMPACT_PARTICLE_FIELDS.contains(field.getName())
								&& !type.getSimpleName().equals("TextureAtlasSprite")) {
							continue;
						}
						if (type == int.class || type == float.class || type == double.class || type == boolean.class
								|| type == long.class) {
							Object value = field.get(particle);
							// Gson refuses NaN and the infinities, which some particles hold.
							if (!(value instanceof Double d && !Double.isFinite(d))
									&& !(value instanceof Float f && !Float.isFinite(f))) {
								entry.putIfAbsent(field.getName(), value);
							}
						} else if (type.getSimpleName().equals("TextureAtlasSprite") && field.get(particle) != null) {
							Object sprite = field.get(particle);
							Object contents = sprite.getClass().getMethod("contents").invoke(sprite);
							entry.put("sprite", String.valueOf(contents.getClass().getMethod("name").invoke(contents)));
						}
					}
				}
			} catch (ReflectiveOperationException e) {
				throw new IllegalStateException(e);
			}
			out.add(entry);
		}
		return out;
	}

	private static void collectParticles(Object o, List<Object> out, int depth, Set<Object> seen)
			throws ReflectiveOperationException {
		if (o == null || depth > 5 || !seen.add(o)) {
			return;
		}
		for (Class<?> c = o.getClass(); c != null; c = c.getSuperclass()) {
			if (c.getName().equals("net.minecraft.client.particle.Particle")) {
				out.add(o);
				return;
			}
		}
		if (o instanceof Map<?, ?> map) {
			for (Object value : new ArrayList<>(map.values())) {
				collectParticles(value, out, depth + 1, seen);
			}
			return;
		}
		if (o instanceof Iterable<?> iterable) {
			for (Object value : iterable) {
				collectParticles(value, out, depth + 1, seen);
			}
			return;
		}
		if (!o.getClass().getName().startsWith("net.minecraft.client.particle.")) {
			return;
		}
		for (Class<?> c = o.getClass(); c != null && c != Object.class; c = c.getSuperclass()) {
			for (Field field : c.getDeclaredFields()) {
				if (java.lang.reflect.Modifier.isStatic(field.getModifiers()) || field.getType().isPrimitive()) {
					continue;
				}
				field.setAccessible(true);
				collectParticles(field.get(o), out, depth + 1, seen);
			}
		}
	}

	/** Sets the synced numbers of a menu (furnace progress, brewing time, anvil cost, enchantment offers), in packet property order. */
	private static void applyData(AbstractContainerMenu menu, String kind, List<Integer> data) {
		try {
			switch (kind) {
				case "furnace", "blast_furnace", "smoker", "brewing" -> {
					for (Class<?> c = menu.getClass(); c != null; c = c.getSuperclass()) {
						for (Field field : c.getDeclaredFields()) {
							if (ContainerData.class.isAssignableFrom(field.getType())) {
								field.setAccessible(true);
								ContainerData target = (ContainerData) field.get(menu);
								for (int i = 0; i < data.size(); i++) {
									target.set(i, data.get(i));
								}
								return;
							}
						}
					}
					throw new IllegalStateException("no ContainerData in " + kind);
				}
				case "anvil" -> {
					for (Field field : menu.getClass().getDeclaredFields()) {
						if (DataSlot.class.isAssignableFrom(field.getType())) {
							field.setAccessible(true);
							((DataSlot) field.get(menu)).set(data.get(0));
							return;
						}
					}
					throw new IllegalStateException("no DataSlot in anvil menu");
				}
				case "enchanting" -> {
					String[] arrays = {"costs", "enchantClue", "levelClue"};
					int[] starts = {0, 4, 7};
					for (int a = 0; a < 3; a++) {
						Field field = menu.getClass().getDeclaredField(arrays[a]);
						field.setAccessible(true);
						int[] values = (int[]) field.get(menu);
						for (int i = 0; i < 3; i++) {
							if (starts[a] + i < data.size()) {
								values[i] = data.get(starts[a] + i);
							}
						}
					}
					if (data.size() > 3) {
						Field seed = menu.getClass().getDeclaredField("enchantmentSeed");
						seed.setAccessible(true);
						((DataSlot) seed.get(menu)).set(data.get(3));
					}
				}
				default -> throw new IllegalStateException("window kind " + kind + " takes no data");
			}
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
	}

	private static MenuType<ChestMenu> chestType(int rows) {
		return switch (rows) {
			case 1 -> MenuType.GENERIC_9x1;
			case 2 -> MenuType.GENERIC_9x2;
			case 3 -> MenuType.GENERIC_9x3;
			case 4 -> MenuType.GENERIC_9x4;
			case 5 -> MenuType.GENERIC_9x5;
			case 6 -> MenuType.GENERIC_9x6;
			default -> throw new IllegalStateException("chest rows need 1..6");
		};
	}

	private static String stackText(ItemStack stack) {
		return stack.isEmpty() ? null : itemId(stack.getItem()) + "*" + stack.getCount();
	}

	private int rulesFor = -1;

	private Map<String, Object> uiState(Minecraft mc) {
		Map<String, Object> ui = new LinkedHashMap<>();
		ui.put("screen", mc.screen == null ? null : mc.screen.getClass().getSimpleName());
		AbstractContainerMenu menu = mc.player.containerMenu;
		ui.put("window", menu.containerId);
		ui.put("cursor", stackText(menu.getCarried()));
		List<String> slots = new ArrayList<>();
		for (Slot slot : menu.slots) {
			slots.add(stackText(slot.getItem()));
		}
		ui.put("slots", slots);
		if (menu != mc.player.inventoryMenu && menu.containerId == 0) {
			List<String> own = new ArrayList<>();
			for (Slot slot : mc.player.inventoryMenu.slots) {
				own.add(stackText(slot.getItem()));
			}
			ui.put("inventory", own);
		}
		if (scenario.slotRules && menu.containerId != 0 && rulesFor != menu.containerId) {
			rulesFor = menu.containerId;
			List<Object> rules = new ArrayList<>();
			for (Slot slot : menu.slots) {
				List<Integer> accepted = new ArrayList<>();
				for (Item item : BuiltInRegistries.ITEM) {
					if (slot.mayPlace(new ItemStack(item))) {
						accepted.add(BuiltInRegistries.ITEM.getId(item));
					}
				}
				rules.add(accepted);
			}
			ui.put("rules", rules);
			if (recipesPacket != null) {
				ui.put("update_recipes", packetWire(recipesPacket));
			}
			List<Integer> limits = new ArrayList<>();
			for (Slot slot : menu.slots) {
				limits.add(slot.getMaxStackSize());
			}
			ui.put("limits", limits);
		}
		if (scenario.tooltips && tick == scenario.totalTicks() - 1) {
			List<Object> tips = new ArrayList<>();
			for (Slot slot : menu.slots) {
				ItemStack stack = slot.getItem();
				if (stack.isEmpty()) {
					tips.add(null);
					continue;
				}
				List<String> lines = new ArrayList<>();
				for (Component line : stack.getTooltipLines(Item.TooltipContext.of(mc.level), mc.player,
						TooltipFlag.NORMAL)) {
					lines.add(line.getString());
				}
				tips.add(lines);
			}
			ui.put("tooltips", tips);
		}
		return ui;
	}

	private static ServerPlayer serverPlayer(Minecraft mc) {
		IntegratedServer server = mc.getSingleplayerServer();
		if (server == null || server.getPlayerList().getPlayers().isEmpty()) {
			return null;
		}
		return server.getPlayerList().getPlayers().get(0);
	}

	private static void deleteTree(File file) {
		if (!file.exists()) {
			return;
		}
		File[] children = file.listFiles();
		if (children != null) {
			for (File child : children) {
				deleteTree(child);
			}
		}
		if (!file.delete()) {
			throw new IllegalStateException("cannot delete " + file);
		}
	}

	private static void log(String message) {
		System.out.println("[mako-oracle] " + message);
	}
}
