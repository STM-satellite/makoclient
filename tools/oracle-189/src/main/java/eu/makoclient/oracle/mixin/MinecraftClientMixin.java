package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.Bench;
import eu.makoclient.oracle.Oracle;
import net.minecraft.client.MinecraftClient;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MinecraftClient.class)
public abstract class MinecraftClientMixin {
	@Inject(method = "runGameLoop", at = @At("HEAD"))
	private void makoBenchFrame(CallbackInfo ci) {
		Bench.beforeFrame((MinecraftClient) (Object) this);
		eu.makoclient.oracle.Shot.beforeFrame((MinecraftClient) (Object) this);
		eu.makoclient.oracle.ParticleProbe.beforeFrame((MinecraftClient) (Object) this);
		eu.makoclient.oracle.HandProbe.beforeFrame((MinecraftClient) (Object) this);
	}

	@Inject(method = "tick", at = @At("HEAD"))
	private void makoOracleBeforeTick(CallbackInfo ci) {
		Oracle.get().beforeTick((MinecraftClient) (Object) this);
		Bench.beforeTick((MinecraftClient) (Object) this);
		eu.makoclient.oracle.GrimControl.beforeTick((MinecraftClient) (Object) this);
	}

	@Inject(method = "tick", at = @At("TAIL"))
	private void makoOracleAfterTick(CallbackInfo ci) {
		Oracle.get().afterTick((MinecraftClient) (Object) this);
		eu.makoclient.oracle.GrimControl.afterTick((MinecraftClient) (Object) this);
	}
}
