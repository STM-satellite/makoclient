package eu.makoclient.oracle;

final class Input {
	final boolean first;
	final boolean forward;
	final boolean back;
	final boolean left;
	final boolean right;
	final boolean jump;
	final boolean sneak;
	final boolean sprint;
	final boolean attackHeld;
	final boolean click;
	final boolean useHeld;
	final boolean useClick;
	final boolean pick;
	final Float yaw;
	final Float pitch;
	final double[] velocity;
	final Integer slot;
	final int[] hotbarKeys;
	final boolean drop;
	final boolean swap;
	final int f5;
	/** F1: flips whether the HUD is hidden. */
	final boolean f1;
	final boolean tab;
	final boolean chat;
	final double[] turn;
	/** F2 goes down on this tick, through the keyboard handler, so it also reaches an open screen. */
	final boolean screenshotKey;
	/** Wheel turns of this tick, as the window reports them, before the tick runs. */
	final double[] scroll;
	/** The mouse moved this far (window pixels) on this tick, or null. */
	final double[] mouse;

	Input(Scenario.Step step, boolean first) {
		int bits = 0;
		String keys = step.keys;
		if (keys.indexOf('W') >= 0) bits |= 1;
		if (keys.indexOf('S') >= 0) bits |= 2;
		if (keys.indexOf('A') >= 0) bits |= 4;
		if (keys.indexOf('D') >= 0) bits |= 8;
		if (keys.indexOf('J') >= 0) bits |= 16;
		if (keys.indexOf('N') >= 0) bits |= 32;
		if (keys.indexOf('R') >= 0) bits |= 64;
		if (step.input != null) {
			bits = step.input;
		}
		forward = (bits & 1) != 0;
		back = (bits & 2) != 0;
		left = (bits & 4) != 0;
		right = (bits & 8) != 0;
		jump = (bits & 16) != 0;
		sneak = (bits & 32) != 0;
		sprint = (bits & 64) != 0;
		attackHeld = keys.indexOf('L') >= 0;
		click = keys.indexOf('C') >= 0 || attackHeld && first;
		useHeld = keys.indexOf('U') >= 0;
		useClick = keys.indexOf('V') >= 0 || useHeld && first;
		pick = keys.indexOf('M') >= 0 && first;
		f5 = first ? step.f5 : 0;
		f1 = first && step.f1;
		tab = step.tab;
		chat = step.chat;
		drop = first && step.drop_key;
		swap = first && step.swap_key;
		turn = first ? step.turn : null;
		this.first = first;
		screenshotKey = first && step.screenshotKey;
		scroll = first ? step.scroll : null;
		mouse = first ? step.mouse : null;
		yaw = step.yaw;
		pitch = step.pitch;
		velocity = first ? step.velocity : null;
		slot = first ? step.slot : null;
		hotbarKeys = first && step.hotbar_keys != null ? step.hotbar_keys : new int[0];
	}
}
