package eu.makoclient.oracle;

import com.google.gson.Gson;
import com.google.gson.reflect.TypeToken;
import java.io.File;
import java.io.IOException;
import java.io.Reader;
import java.io.Writer;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.events.GuiEventListener;
import net.minecraft.client.gui.screens.ConnectScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.client.multiplayer.resolver.ServerAddress;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.network.chat.Component;

/**
 * Resource pack mode: the real client joins tools/pack-fixture-server.py once per scenario in
 * `-Dmako.oracle.packscenarios`, presses a button of the consent screen (the scenario's
 * "press": 0 first button, 1 second, -1 none), waits for the server to end the connection and
 * goes on to the next scenario. The server logs what the client sent.
 */
final class PackSession {
	private enum Phase { TITLE, CONNECT, PROMPT, PLAY, END, DONE }

	private static final String ADDRESS = System.getProperty("mako.oracle.packserver");
	private static final String SCENARIOS = System.getProperty("mako.oracle.packscenarios");
	private static final int PROMPT_TICKS = 600;
	private static final int END_TICKS = 1200;

	private static List<Map<String, Object>> scenarios;
	private static Phase phase = Phase.TITLE;
	private static int index = -1;
	private static int ticks;
	private static int levelTicks;
	private static int promptAge;
	private static int promptsSeen;
	private static Screen lastPrompt;
	private static int nextStep;
	private static String lastObserved = "";
	private static boolean optionsSet;
	private static boolean disconnectProbed;
	private static String pendingShot;
	private static Set<String> shotsBefore = new HashSet<>();
	private static int shotAge;
	private static final List<Map<String, Object>> RESULTS = new ArrayList<>();

	private PackSession() {
	}

	static boolean active() {
		return ADDRESS != null && SCENARIOS != null;
	}

	static void tick(Minecraft mc) {
		try {
			step(mc);
		} catch (Exception e) {
			e.printStackTrace();
			log("FAILED " + e);
			mc.stop();
		}
	}

	private static void step(Minecraft mc) throws Exception {
		if (scenarios == null) {
			try (Reader reader = Files.newBufferedReader(new File(SCENARIOS).toPath(), StandardCharsets.UTF_8)) {
				scenarios = new Gson().fromJson(reader, new TypeToken<List<Map<String, Object>>>() { }.getType());
			}
			log("loaded " + scenarios.size() + " pack scenarios");
		}
		ticks++;
		Screen screen = mc.screen;
		String name = screen == null ? "none" : screen.getClass().getSimpleName();
		if (!optionsSet && mc.options != null) {
			optionsSet = true;
			mc.options.pauseOnLostFocus = false;
			if (Boolean.getBoolean("mako.oracle.shots")) {
				// Fixed look for screenshots: GUI scale 2, like the integrated-world shots.
				mc.options.guiScale().set(2);
			}
		}
		collectShot(mc);
		switch (phase) {
			case TITLE -> {
				if (ticks % 200 == 0) {
					log("waiting on screen " + name + " overlay " + (mc.getOverlay() != null));
				}
				if (screen != null && mc.getOverlay() == null && ticks > 60) {
					index++;
					if (index >= scenarios.size()) {
						phase = Phase.DONE;
						log("all pack scenarios done");
						mc.stop();
						return;
					}
					log("scenario " + scenarios.get(index).get("name"));
					look(mc, scenarios.get(index));
					if (scenarios.get(index).get("packs") instanceof String packs) {
						installPacks(mc, packs);
					}
					ServerData data = new ServerData("pack", ADDRESS, ServerData.Type.OTHER);
					ConnectScreen.startConnecting(screen, mc, ServerAddress.parseString(ADDRESS), data, false, null);
					boolean play = "play".equals(scenarios.get(index).get("stage"));
					phase = play ? Phase.PLAY : Phase.PROMPT;
					ticks = 0;
					levelTicks = 0;
					promptAge = 0;
					promptsSeen = 0;
					lastPrompt = null;
					nextStep = 0;
					disconnectProbed = false;
				}
			}
			case PROMPT -> {
				if (name.contains("PackConfirmScreen")) {
					int press = ((Number) scenarios.get(index).getOrDefault("press", 0)).intValue();
					if (screen != lastPrompt) {
						lastPrompt = screen;
						probe(mc, "prompt");
					}
					if (ticks > 20 && press >= 0) {
						press(screen, press);
						phase = Phase.END;
						ticks = 0;
					}
				} else if (name.contains("Disconnected") || ticks > PROMPT_TICKS) {
					log("no prompt (" + name + ")");
					phase = Phase.END;
					ticks = 0;
				}
			}
			case PLAY -> play(mc, screen, name);
			case END -> {
				boolean over = name.contains("Disconnected") || screen instanceof TitleScreen;
				if (name.contains("Disconnected") && !disconnectProbed) {
					disconnectProbed = true;
					probe(mc, "disconnected");
				}
				if (over || ticks > END_TICKS) {
					log("scenario over on " + name + " after " + ticks + " ticks");
					if (mc.level != null || mc.getConnection() != null) {
						mc.disconnect(new TitleScreen(), false);
					} else {
						mc.setScreen(new TitleScreen());
					}
					phase = Phase.TITLE;
					ticks = 0;
				}
			}
			default -> { }
		}
	}

	/**
	 * Play-state scenario: the server joins the client to a world and scripts packets; the consent
	 * screen is answered from the scenario's "presses" (one entry per screen that appears, -1 to leave
	 * it open), and "steps" (tick since the world appeared) open the pause menu, press buttons by
	 * their text, probe the screen's text and save frames.
	 */
	@SuppressWarnings("unchecked")
	private static void play(Minecraft mc, Screen screen, String name) throws Exception {
		Map<String, Object> scenario = scenarios.get(index);
		if (mc.level != null) {
			levelTicks++;
		}
		if (levelTicks > 0 && levelTicks % 200 == 0) {
			log("play tick " + levelTicks + " on screen " + name);
		}
		observe(mc, name);
		if (name.contains("PackConfirmScreen")) {
			if (screen != lastPrompt) {
				lastPrompt = screen;
				promptAge = 0;
				probe(mc, "prompt-" + promptsSeen);
			}
			promptAge++;
			if (promptAge == 10 && promptsSeen == 0 && scenario.get("prompt_shot") != null) {
				takeShot(mc, (String) scenario.get("prompt_shot"));
			}
			List<Number> presses = (List<Number>) scenario.getOrDefault("presses", List.of());
			if (promptAge == 25 && promptsSeen < presses.size() && presses.get(promptsSeen).intValue() >= 0) {
				press(screen, presses.get(promptsSeen).intValue());
			}
			if (promptAge == 25) {
				promptsSeen++;
			}
		}
		List<Map<String, Object>> steps = (List<Map<String, Object>>) scenario.getOrDefault("steps", List.of());
		while (nextStep < steps.size() && mc.level != null
				&& ((Number) steps.get(nextStep).get("tick")).intValue() <= levelTicks) {
			Map<String, Object> step = steps.get(nextStep++);
			String action = (String) step.get("do");
			log("step " + step);
			switch (action) {
				case "click" -> click(mc.screen, number(step, "x"), number(step, "y"));
				case "move" -> Oracle.moveCursor(mc, number(step, "x"), number(step, "y"));
				case "scroll" -> mc.screen.mouseScrolled(number(step, "x"), number(step, "y"), 0.0, number(step, "by"));
				case "drop" -> drop(mc, (List<String>) step.get("files"));
				case "open" -> openScreen(mc, (String) step.get("screen"));
				case "press" -> pressText(mc.screen, (String) step.get("text"));
				case "type" -> typeText(mc.screen, (String) step.get("text"));
				case "hover" -> hoverText(mc, (String) step.get("text"));
				case "scroll_field" -> setScrollField(mc.screen, ((Number) step.get("value")).doubleValue());
				case "probe" -> probe(mc, (String) step.get("name"));
				case "shot" -> takeShot(mc, (String) step.get("name"));
				case "burst" -> burst(mc, (String) step.get("name"));
				case "close" -> mc.setScreen(null);
				case "state" -> playerState(mc, (String) step.get("name"));
				case "language" -> setLanguage(mc, (String) step.get("code"));
				case "relayout" -> mc.resizeDisplay();
				default -> throw new IllegalStateException("unknown step " + action);
			}
			return;
		}
		if (name.contains("Disconnected") && !disconnectProbed) {
			disconnectProbed = true;
			probe(mc, "disconnected");
		}
		int limit = ((Number) scenario.getOrDefault("end_ticks", 600)).intValue();
		if (name.contains("Disconnected") || (levelTicks > limit && nextStep >= steps.size()) || ticks > limit + 2000) {
			log("play scenario over on " + name + " after " + levelTicks + " level ticks");
			phase = Phase.END;
			ticks = END_TICKS - 40;
		}
	}

	private static double number(Map<String, Object> step, String key) {
		return ((Number) step.get(key)).doubleValue();
	}

	private static void click(Screen screen, double x, double y) {
		net.minecraft.client.input.MouseButtonEvent event = new net.minecraft.client.input.MouseButtonEvent(x, y,
				new net.minecraft.client.input.MouseButtonInfo(0, 0));
		screen.mouseClicked(event, false);
		screen.mouseReleased(event);
	}

	/** A folder named by a scenario, relative to the folder above the scenario file's own. */
	private static Path fixtures(String name) {
		return new File(SCENARIOS).toPath().toAbsolutePath().getParent().getParent().resolve(name);
	}

	/** Drops files of the scenario's "drop_from" folder on the open screen, as the window does. */
	private static void drop(Minecraft mc, List<String> files) {
		List<Path> paths = new ArrayList<>();
		for (String file : files) {
			paths.add(fixtures((String) scenarios.get(index).get("drop_from")).resolve(file));
		}
		mc.screen.onFilesDrop(paths);
	}

	/** Fills the resourcepacks folder with the zips of the scenario's "packs" folder, nothing else. */
	private static void installPacks(Minecraft mc, String from) throws IOException {
		Path folder = mc.getResourcePackDirectory();
		Files.createDirectories(folder);
		File[] old = folder.toFile().listFiles();
		for (File file : old == null ? new File[0] : old) {
			try (var paths = Files.walk(file.toPath())) {
				for (Path path : paths.sorted(java.util.Comparator.reverseOrder()).toList()) {
					Files.delete(path);
				}
			}
		}
		File[] packs = fixtures(from).toFile().listFiles();
		for (File pack : packs == null ? new File[0] : packs) {
			try (var paths = Files.walk(pack.toPath())) {
				for (Path path : paths.toList()) {
					Path to = folder.resolve(pack.getName()).resolve(pack.toPath().relativize(path).toString());
					if (!Files.isDirectory(to)) {
						Files.copy(path, to);
					}
				}
			}
		}
	}

	/** The window size and the Monochrome Logo setting a screenshot scenario asks for. */
	@SuppressWarnings("unchecked")
	private static void look(Minecraft mc, Map<String, Object> scenario) {
		if (!Boolean.getBoolean("mako.oracle.shots")) {
			return;
		}
		List<Number> window = (List<Number>) scenario.getOrDefault("window", List.of(854, 480));
		mc.getWindow().setWindowed(window.get(0).intValue(), window.get(1).intValue());
		mc.options.darkMojangStudiosBackground().set(Boolean.TRUE.equals(scenario.get("monochrome")));
	}

	/** Records every change of the open screen and of whether the chunk at 0,0 is in, with the world's tick count. */
	private static void observe(Minecraft mc, String screen) throws IOException {
		boolean chunk = mc.level != null && mc.level.getChunkSource().hasChunk(0, 0);
		String now = scenarios.get(index).get("name") + " " + screen + " chunk " + chunk;
		if (now.equals(lastObserved)) {
			return;
		}
		lastObserved = now;
		Map<String, Object> entry = new LinkedHashMap<>();
		entry.put("scenario", scenarios.get(index).get("name"));
		entry.put("label", "observe");
		entry.put("levelTicks", levelTicks);
		entry.put("screen", screen);
		entry.put("chunk", chunk);
		record(entry);
	}

	/** What the client holds about its own player: the values a Respawn keeps or resets. */
	private static void playerState(Minecraft mc, String label) throws IOException {
		LocalPlayer player = mc.player;
		Map<String, Object> entry = new LinkedHashMap<>();
		entry.put("scenario", scenarios.get(index).get("name"));
		entry.put("label", label);
		entry.put("levelTicks", levelTicks);
		if (player != null) {
			entry.put("health", player.getHealth());
			entry.put("absorption", player.getAbsorptionAmount());
			entry.put("air", player.getAirSupply());
			entry.put("frozen", player.getTicksFrozen());
			entry.put("on_fire", player.isOnFire());
			entry.put("fall_flying", player.isFallFlying());
			entry.put("speed_base", player.getAttributeBaseValue(Attributes.MOVEMENT_SPEED));
			entry.put("speed", player.getAttributeValue(Attributes.MOVEMENT_SPEED));
			entry.put("y", player.getY());
			entry.put("vy", player.getDeltaMovement().y);
		}
		record(entry);
	}

	private static void record(Map<String, Object> entry) throws IOException {
		RESULTS.add(entry);
		log("probe " + entry);
		File out = new File(System.getProperty("mako.oracle.out", "."), "packsession.json");
		try (Writer writer = Files.newBufferedWriter(out.toPath(), StandardCharsets.UTF_8)) {
			new com.google.gson.GsonBuilder().setPrettyPrinting().create().toJson(RESULTS, writer);
		}
	}

	/** Switches the game's language as the language screen does; "relayout" after the reload rebuilds the open screen. */
	private static void setLanguage(Minecraft mc, String code) throws Exception {
		mc.getLanguageManager().setSelected(code);
		net.minecraft.client.Options.class.getField("languageCode").set(mc.options, code);
		mc.reloadResourcePacks();
	}

	private static void openScreen(Minecraft mc, String which) throws Exception {
		if ("chat".equals(which)) {
			Class<?> chat = Class.forName("net.minecraft.client.gui.screens.ChatScreen");
			for (java.lang.reflect.Constructor<?> constructor : chat.getConstructors()) {
				Class<?>[] types = constructor.getParameterTypes();
				if (types.length >= 1 && types[0] == String.class) {
					Object[] args = new Object[types.length];
					args[0] = "";
					for (int i = 1; i < types.length; i++) {
						args[i] = types[i] == boolean.class ? Boolean.FALSE : null;
					}
					mc.setScreen((Screen) constructor.newInstance(args));
					return;
				}
			}
			throw new IllegalStateException("no ChatScreen(String, ...)");
		}
		if (!"pause".equals(which)) {
			throw new IllegalStateException("unknown screen " + which);
		}
		Class<?> type = Class.forName("net.minecraft.client.gui.screens.PauseScreen");
		for (java.lang.reflect.Constructor<?> constructor : type.getConstructors()) {
			Class<?>[] types = constructor.getParameterTypes();
			if (types.length == 1 && types[0] == boolean.class) {
				mc.setScreen((Screen) constructor.newInstance(true));
				return;
			}
		}
		throw new IllegalStateException("no PauseScreen(boolean)");
	}

	private static List<AbstractWidget> widgets(Screen screen) {
		List<AbstractWidget> out = new ArrayList<>();
		for (GuiEventListener child : screen.children()) {
			collect(child, out, 0);
		}
		return out;
	}

	/** The widget itself and, one level down, whatever a list widget reports from children(). */
	private static void collect(Object child, List<AbstractWidget> out, int depth) {
		if (child instanceof AbstractWidget widget) {
			out.add(widget);
		}
		if (depth >= 3) {
			return;
		}
		try {
			Object inner = child.getClass().getMethod("children").invoke(child);
			if (inner instanceof List<?> list) {
				for (Object item : list) {
					collect(item, out, depth + 1);
				}
			}
		} catch (ReflectiveOperationException | RuntimeException e) {
			// not a container
		}
	}

	/** Moves the pointer to the middle of the first widget whose text contains `text`, so the next frames show its tooltip. */
	private static void hoverText(Minecraft mc, String text) {
		for (AbstractWidget widget : widgets(mc.screen)) {
			if (widget.getMessage().getString().toLowerCase().contains(text.toLowerCase())) {
				log("hover [" + widget.getMessage().getString() + "]");
				Oracle.moveCursor(mc, widget.getX() + widget.getWidth() / 2.0, widget.getY() + widget.getHeight() / 2.0);
				return;
			}
		}
		throw new IllegalStateException("no widget with text " + text);
	}

	private static void pressText(Screen screen, String text) throws Exception {
		for (AbstractWidget widget : widgets(screen)) {
			if (widget instanceof Button button && button.getMessage().getString().toLowerCase().contains(text.toLowerCase())) {
				log("press button [" + button.getMessage().getString() + "]");
				for (Field field : Button.class.getDeclaredFields()) {
					if (Button.OnPress.class.isAssignableFrom(field.getType())) {
						field.setAccessible(true);
						((Button.OnPress) field.get(button)).onPress(button);
						return;
					}
				}
			}
		}
		throw new IllegalStateException("no button with text " + text);
	}

	/** Sets the number field named "scroll" of the open screen (the credits roll's position) and logs the fields. */
	private static void setScrollField(Screen screen, double value) throws Exception {
		StringBuilder names = new StringBuilder();
		for (Field field : screen.getClass().getDeclaredFields()) {
			names.append(field.getType().getSimpleName()).append(' ').append(field.getName()).append(", ");
		}
		log("fields of " + screen.getClass().getName() + ": " + names);
		Field field = screen.getClass().getDeclaredField("scroll");
		field.setAccessible(true);
		if (field.getType() == float.class) {
			field.setFloat(screen, (float) value);
		} else {
			field.setDouble(screen, value);
		}
	}

	/** Types into the first text box of the screen (the pack search box). */
	private static void typeText(Screen screen, String text) throws Exception {
		for (AbstractWidget widget : widgets(screen)) {
			if (widget instanceof EditBox box) {
				box.setFocused(true);
				box.insertText(text);
				return;
			}
		}
		throw new IllegalStateException("no text box on the screen");
	}

	/** Logs and stores the screen's class, title, Component fields and widgets with their text and rectangle. */
	private static void probe(Minecraft mc, String label) {
		Screen screen = mc.screen;
		Map<String, Object> entry = new LinkedHashMap<>();
		entry.put("scenario", scenarios.get(index).get("name"));
		entry.put("label", label);
		entry.put("levelTicks", levelTicks);
		if (screen != null) {
			entry.put("class", screen.getClass().getName());
			entry.put("title", screen.getTitle().getString());
			List<String> texts = new ArrayList<>();
			for (Class<?> type = screen.getClass(); type != null && type != Object.class; type = type.getSuperclass()) {
				for (Field field : type.getDeclaredFields()) {
					try {
						field.setAccessible(true);
						Object value = field.get(screen);
						if (value instanceof Component component) {
							texts.add(type.getSimpleName() + "." + field.getName() + "=" + component.getString());
						}
					} catch (ReflectiveOperationException | RuntimeException e) {
						// skip fields that cannot be read
					}
				}
			}
			entry.put("texts", texts);
			List<String> found = new ArrayList<>();
			for (AbstractWidget widget : widgets(screen)) {
				found.add(widget.getClass().getSimpleName() + "|" + widget.getMessage().getString() + "|"
						+ widget.getX() + "," + widget.getY() + "," + widget.getWidth() + "," + widget.getHeight());
			}
			entry.put("widgets", found);
		}
		RESULTS.add(entry);
		log("probe " + entry);
		File out = new File(System.getProperty("mako.oracle.out", "."), "packsession.json");
		try (Writer writer = Files.newBufferedWriter(out.toPath(), StandardCharsets.UTF_8)) {
			new com.google.gson.GsonBuilder().setPrettyPrinting().create().toJson(RESULTS, writer);
		} catch (IOException e) {
			log("cannot write " + out + ": " + e);
		}
	}

	private static void takeShot(Minecraft mc, String name) {
		File dir = new File(mc.gameDirectory, "screenshots");
		shotsBefore = pngNames(dir);
		pendingShot = name;
		shotAge = 0;
		Screenshot.grab(mc.gameDirectory, mc.getMainRenderTarget(), message -> { });
		log("screenshot " + name);
	}

	/** A frame that may follow the last one by a single tick: each is written into a folder of its own. */
	private static void burst(Minecraft mc, String name) throws IOException {
		Map<String, Object> entry = new LinkedHashMap<>();
		entry.put("scenario", scenarios.get(index).get("name"));
		entry.put("label", name);
		entry.put("levelTicks", levelTicks);
		entry.put("millis", System.currentTimeMillis());
		entry.put("overlay", mc.getOverlay() == null ? "none" : mc.getOverlay().getClass().getSimpleName());
		RESULTS.add(entry);
		File dir = new File(new File(System.getProperty("mako.oracle.out", "."), "burst"), name);
		Files.createDirectories(dir.toPath());
		Screenshot.grab(dir, mc.getMainRenderTarget(), message -> { });
	}

	/** Moves the file the game wrote (on another thread, under a timestamp name) into the output folder. */
	private static void collectShot(Minecraft mc) {
		if (pendingShot == null) {
			return;
		}
		shotAge++;
		File dir = new File(mc.gameDirectory, "screenshots");
		for (String file : pngNames(dir)) {
			if (shotsBefore.contains(file)) {
				continue;
			}
			File to = new File(new File(System.getProperty("mako.oracle.out", "."), "screenshots"), pendingShot + ".png");
			to.getParentFile().mkdirs();
			try {
				Files.move(new File(dir, file).toPath(), to.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
			} catch (IOException e) {
				continue;
			}
			pendingShot = null;
			return;
		}
		if (shotAge > 200) {
			log("screenshot " + pendingShot + " was not saved");
			pendingShot = null;
		}
	}

	private static Set<String> pngNames(File dir) {
		Set<String> names = new HashSet<>();
		String[] listed = dir.list((d, n) -> n.endsWith(".png"));
		if (listed != null) {
			names.addAll(Arrays.asList(listed));
		}
		return names;
	}

	/** Presses the nth button of the screen the way a click would. */
	private static void press(Screen screen, int index) throws Exception {
		List<Button> buttons = new ArrayList<>();
		for (GuiEventListener child : screen.children()) {
			if (child instanceof Button button) {
				buttons.add(button);
			}
		}
		StringBuilder names = new StringBuilder();
		for (Button button : buttons) {
			names.append('[').append(button.getMessage().getString()).append(']');
		}
		log("screen " + screen.getClass().getName() + " buttons " + names + " press " + index);
		Button button = buttons.get(index);
		for (Field field : Button.class.getDeclaredFields()) {
			if (Button.OnPress.class.isAssignableFrom(field.getType())) {
				field.setAccessible(true);
				((Button.OnPress) field.get(button)).onPress(button);
				return;
			}
		}
		throw new IllegalStateException("no press handler on " + button);
	}

	private static void log(String message) {
		System.out.println("[mako-oracle] " + message);
	}
}
