package eu.makoclient.oracle;

import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.chat.Component;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.Leashable;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Mob;
import net.minecraft.world.entity.player.Input;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.Vec3;

/**
 * Asks the real client, for every entity type, state, held item, hand and sneak key, what a right
 * click does on the client: the same two calls MultiPlayerGameMode makes after it sends the
 * packets (interactAt, then interactOn). Only answers other than "pass" are written. A code is the
 * call that took the click (A: Interact At, I: Interact) and the swing source (C: the client
 * swings, S: the server swings, N: none); F is a fail from Interact.
 */
final class EntityUseProbe {
	private static final String[] VARIANTS = {"adult", "baby", "tamed", "tame_other", "owned", "baby_tamed",
			"baby_tame_other", "baby_owned", "saddled", "baby_saddled", "tamed_saddled", "body", "owned_body",
			"tamed_body", "leashed", "leashed_other", "baby_leashed", "tamed_leashed", "owned_leashed",
			"saddled_leashed", "hurt", "tamed_hurt", "tame_other_hurt", "owned_hurt", "baby_hurt", "sheared",
			"brown", "ridden", "ridden_two", "saddled_ridden", "tamed_ridden", "chested", "tamed_chested",
			"holding", "angry", "owned_angry", "lying", "weathered", "dancing", "no_pumpkin", "sleeping", "sitting", "creative", "creative_baby", "creative_tamed",
			"creative_owned", "creative_saddled", "creative_leashed", "other_leash", "other_leash_leashed",
			"owned_sitting", "owned_sitting_hurt", "owned_sitting_leashed", "owned_sitting_body", "baby_owned_sitting",
			"baby_saddled_leashed", "tamed_saddled_hurt", "tamed_saddled_leashed", "owned_body_hurt",
			"tamed_chested_leashed", "baby_hurt_leashed", "saddled_ridden_leashed", "baby_sheared",
			"baby_sheared_leashed", "creative_owned_sitting", "creative_baby_leashed"};

	private EntityUseProbe() {
	}

	static Map<String, Object> run(Minecraft mc) {
		LocalPlayer player = mc.player;
		List<String> names = new ArrayList<>();
		List<ItemStack> stacks = new ArrayList<>();
		for (Item item : BuiltInRegistries.ITEM) {
			names.add(BuiltInRegistries.ITEM.getKey(item).getPath());
			stacks.add(new ItemStack(item));
		}
		ItemStack named = new ItemStack(BuiltInRegistries.ITEM.getValue(net.minecraft.resources.Identifier.parse("minecraft:name_tag")));
		named.set(DataComponents.CUSTOM_NAME, Component.literal("Probe"));
		names.add("name_tag+name");
		stacks.add(named);

		Map<String, Object> results = new LinkedHashMap<>();
		Map<String, Object> states = new LinkedHashMap<>();
		List<String> probed = new ArrayList<>();
		ItemStack heldMain = player.getMainHandItem().copy();
		ItemStack heldOff = player.getOffhandItem().copy();
		long calls = 0;
		for (EntityType<?> type : BuiltInRegistries.ENTITY_TYPE) {
			String typeName = BuiltInRegistries.ENTITY_TYPE.getKey(type).getPath();
			if (typeName.equals("player")) {
				continue;
			}
			Entity first = type.create(mc.level, EntitySpawnReason.COMMAND);
			if (first == null || !first.isPickable()) {
				continue;
			}
			probed.add(typeName);
			for (String variant : VARIANTS) {
				Entity sample = create(mc, type, variant);
				if (sample == null) {
					continue;
				}
				states.put(typeName + "|" + variant, describe(sample, player));
				player.getAbilities().instabuild = variant.startsWith("creative");
				Entity led = null;
				if (variant.startsWith("other_leash")) {
					Mob cow = (Mob) EntityType.COW.create(mc.level, EntitySpawnReason.COMMAND);
					cow.setId(1_900_010);
					cow.setPos(player.getX() + 1.0, player.getY(), player.getZ() + 2.0);
					mc.level.addEntity(cow);
					cow.setLeashedTo(player, false);
					led = cow;
				}
				for (boolean sneak : new boolean[] {false, true}) {
					Map<String, String> main = new LinkedHashMap<>();
					for (InteractionHand hand : InteractionHand.values()) {
						Entity entity = null;
						Map<String, List<String>> codes = new LinkedHashMap<>();
						for (int i = 0; i < stacks.size(); i++) {
							if (entity == null) {
								entity = create(mc, type, variant);
							}
							sneak(player, sneak);
							player.setItemInHand(InteractionHand.MAIN_HAND, ItemStack.EMPTY);
							player.setItemInHand(InteractionHand.OFF_HAND, ItemStack.EMPTY);
							player.setItemInHand(hand, stacks.get(i).copy());
							String code = probe(player, entity, hand);
							calls++;
							if (!code.equals("P")) {
								codes.computeIfAbsent(code, k -> new ArrayList<>()).add(names.get(i));
								entity = null;
								player.stopRiding();
							}
						}
						// The empty hand.
						entity = create(mc, type, variant);
						sneak(player, sneak);
						player.setItemInHand(InteractionHand.MAIN_HAND, ItemStack.EMPTY);
						player.setItemInHand(InteractionHand.OFF_HAND, ItemStack.EMPTY);
						String code = probe(player, entity, hand);
						player.stopRiding();
						if (!code.equals("P")) {
							codes.computeIfAbsent(code, k -> new ArrayList<>()).add("empty");
						}
						Map<String, String> joined = new LinkedHashMap<>();
						codes.forEach((k, v) -> joined.put(k, String.join(" ", v)));
						String key = typeName + "|" + variant + (sneak ? "|sneak" : "");
						if (hand == InteractionHand.MAIN_HAND) {
							main = joined;
							if (!joined.isEmpty()) {
								results.put(key, joined);
							}
						} else if (!joined.equals(main)) {
							results.put(key + "|off", joined);
						}
					}
				}
				if (led != null) {
					mc.level.removeEntity(led.getId(), Entity.RemovalReason.DISCARDED);
				}
				player.getAbilities().instabuild = false;
			}
			System.out.println("[mako-oracle] entity use probe " + typeName + " done");
		}
		sneak(player, false);
		player.setItemInHand(InteractionHand.MAIN_HAND, heldMain);
		player.setItemInHand(InteractionHand.OFF_HAND, heldOff);
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("calls", calls);
		out.put("items", names.size());
		out.put("types", String.join(" ", probed));
		out.put("results", results);
		out.put("states", states);
		return out;
	}

	private static String probe(LocalPlayer player, Entity entity, InteractionHand hand) {
		try {
			Vec3 point = new Vec3(0.0, entity.getBbHeight() / 2.0, -entity.getBbWidth() / 2.0);
			InteractionResult at = entity.interactAt(player, point, hand);
			if (at instanceof InteractionResult.Success success) {
				return "A" + success.swingSource().name().charAt(0);
			}
			InteractionResult result = player.interactOn(entity, hand);
			if (result instanceof InteractionResult.Success success) {
				return "I" + success.swingSource().name().charAt(0);
			}
			return result instanceof InteractionResult.Fail ? "F" : "P";
		} catch (RuntimeException e) {
			return "X " + e.getClass().getSimpleName();
		}
	}

	/** A fresh entity in the variant's state, or null when the type has no such state. */
	private static Entity create(Minecraft mc, EntityType<?> type, String variant) {
		Entity entity = type.create(mc.level, EntitySpawnReason.COMMAND);
		String name = BuiltInRegistries.ENTITY_TYPE.getKey(type).getPath();
		LocalPlayer player = mc.player;
		entity.setPos(player.getX(), player.getY(), player.getZ() + 2.0);
		if (variant.contains("baby")) {
			boolean done = name.equals("armor_stand") ? call(entity, "setSmall", true) : call(entity, "setBaby", true);
			if (!done || (entity instanceof LivingEntity living && !name.equals("armor_stand") && !living.isBaby())) {
				return null;
			}
		}
		if (variant.contains("tamed") && !call(entity, "setTamed", true)) {
			return null;
		}
		if (variant.contains("tame_other") && !call(entity, "setTame", true, false)) {
			return null;
		}
		if (variant.contains("owned")) {
			if (!call(entity, "setTame", true, false)) {
				return null;
			}
			call(entity, "setOwner", player);
		}
		if (variant.contains("saddled")) {
			// A baby keeps a saddle it was given as an adult, so ask a fresh adult.
			if (!(entity instanceof Mob mob) || !((Mob) type.create(mc.level, EntitySpawnReason.COMMAND)).canUseSlot(EquipmentSlot.SADDLE)) {
				return null;
			}
			mob.setItemSlot(EquipmentSlot.SADDLE, stack("saddle"));
		}
		if (variant.contains("body")) {
			String body = switch (name) {
				case "happy_ghast" -> "white_harness";
				case "wolf" -> "wolf_armor";
				case "horse", "zombie_horse" -> "iron_horse_armor";
				case "llama", "trader_llama" -> "red_carpet";
				case "nautilus", "zombie_nautilus" -> "iron_nautilus_armor";
				default -> null;
			};
			if (body == null || !(entity instanceof Mob mob)) {
				return null;
			}
			mob.setItemSlot(EquipmentSlot.BODY, stack(body));
		}
		if (variant.contains("leashed")) {
			if (!(entity instanceof Leashable leashable)) {
				return null;
			}
			Entity holder = player;
			if (variant.equals("leashed_other")) {
				holder = EntityType.ZOMBIE.create(mc.level, EntitySpawnReason.COMMAND);
				holder.setId(1_900_000);
				holder.setPos(player.getX(), player.getY(), player.getZ() + 3.0);
			}
			leashable.setLeashedTo(holder, false);
		}
		if (variant.contains("ridden")) {
			int riders = variant.equals("ridden_two") ? 2 : 1;
			for (int i = 0; i < riders; i++) {
				Entity rider = EntityType.ZOMBIE.create(mc.level, EntitySpawnReason.COMMAND);
				rider.setId(1_900_001 + i);
				rider.startRiding(entity, true, false);
			}
			if (entity.getPassengers().size() != riders) {
				return null;
			}
		}
		if (variant.contains("chested") && !call(entity, "setChest", true)) {
			return null;
		}
		if (variant.equals("holding")) {
			if (!(entity instanceof Mob mob)) {
				return null;
			}
			mob.setItemSlot(EquipmentSlot.MAINHAND, stack("apple"));
		}
		if (variant.contains("angry") && !call(entity, "setPersistentAngerEndTime", 1_000_000_000L)
				&& !call(entity, "setRemainingPersistentAngerTime", 600)) {
			return null;
		}
		if (variant.equals("lying") && !call(entity, "setOnBack", true)) {
			return null;
		}
		if (variant.equals("weathered") && !callEnum(entity, "setWeatherState", "WEATHERED")) {
			return null;
		}
		if (variant.equals("dancing") && !call(entity, "setDancing", true)) {
			return null;
		}
		if (variant.equals("no_pumpkin") && !call(entity, "setPumpkin", false)) {
			return null;
		}
		if (variant.contains("hurt")) {
			if (!(entity instanceof LivingEntity living)) {
				return null;
			}
			living.setHealth(1.0F);
		}
		if (variant.equals("sleeping")) {
			if (!(entity instanceof LivingEntity living)) {
				return null;
			}
			living.startSleeping(entity.blockPosition());
		}
		if (variant.contains("sitting") && !call(entity, "setInSittingPose", true) && !call(entity, "sitDown")) {
			return null;
		}
		if (variant.contains("sheared") && !call(entity, "setSheared", true)) {
			return null;
		}
		if (variant.equals("brown") && !(name.equals("mooshroom") && callEnum(entity, "setVariant", "BROWN"))) {
			return null;
		}
		entity.refreshDimensions();
		return entity;
	}

	private static void sneak(LocalPlayer player, boolean sneak) {
		player.setShiftKeyDown(sneak);
		player.input.keyPresses = new Input(false, false, false, false, false, sneak, false);
		if (player.isSecondaryUseActive() != sneak) {
			throw new IllegalStateException("cannot set the sneak key");
		}
	}

	/** The synced entity data that differs from the defaults, the equipment and the passenger count. */
	private static Map<String, Object> describe(Entity entity, LocalPlayer player) {
		Map<String, Object> out = new LinkedHashMap<>();
		List<String> data = new ArrayList<>();
		List<SynchedEntityData.DataValue<?>> values = entity.getEntityData().getNonDefaultValues();
		if (values != null) {
			for (SynchedEntityData.DataValue<?> value : values) {
				data.add(value.id() + "=" + value.value().getClass().getSimpleName() + ":" + value.value());
			}
		}
		out.put("data", data);
		if (entity instanceof LivingEntity living) {
			List<String> equipment = new ArrayList<>();
			for (EquipmentSlot slot : EquipmentSlot.values()) {
				if (!living.getItemBySlot(slot).isEmpty()) {
					equipment.add(slot.getName() + "=" + BuiltInRegistries.ITEM.getKey(living.getItemBySlot(slot).getItem()).getPath());
				}
			}
			out.put("equipment", equipment);
			out.put("health", living.getHealth());
			out.put("max_health", living.getMaxHealth());
		}
		out.put("passengers", entity.getPassengers().size());
		if (entity instanceof Leashable leashable && leashable.getLeashHolder() != null) {
			out.put("leash", leashable.getLeashHolder() == player ? "player" : "other");
		}
		return out;
	}

	private static ItemStack stack(String name) {
		return new ItemStack(BuiltInRegistries.ITEM.getValue(net.minecraft.resources.Identifier.parse("minecraft:" + name)));
	}

	private static Method find(Class<?> type, String name, int parameters) {
		for (Class<?> c = type; c != null; c = c.getSuperclass()) {
			for (Method method : c.getDeclaredMethods()) {
				if (method.getName().equals(name) && method.getParameterCount() == parameters && !method.isBridge()) {
					method.setAccessible(true);
					return method;
				}
			}
		}
		return null;
	}

	private static boolean call(Object target, String name, Object... arguments) {
		Method method = find(target.getClass(), name, arguments.length);
		if (method == null) {
			return false;
		}
		try {
			method.invoke(target, arguments);
			return true;
		} catch (ReflectiveOperationException | IllegalArgumentException e) {
			return false;
		}
	}

	private static boolean callEnum(Object target, String name, String constant) {
		Method method = find(target.getClass(), name, 1);
		if (method == null || !method.getParameterTypes()[0].isEnum()) {
			return false;
		}
		for (Object value : method.getParameterTypes()[0].getEnumConstants()) {
			if (((Enum<?>) value).name().equals(constant)) {
				return call(target, name, value);
			}
		}
		return false;
	}
}
