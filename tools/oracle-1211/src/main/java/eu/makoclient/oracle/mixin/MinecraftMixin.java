package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.Oracle;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Minecraft.class)
public abstract class MinecraftMixin {
	@Inject(method = "tick", at = @At("HEAD"))
	private void makoOracleBeforeTick(CallbackInfo ci) {
		Oracle.get().beforeTick((Minecraft) (Object) this);
	}

	@Inject(method = "runTick", at = @At("TAIL"))
	private void makoOracleAfterFrame(CallbackInfo ci) {
		Oracle.get().afterFrame((Minecraft) (Object) this);
	}

	@Inject(method = "tick", at = @At("TAIL"))
	private void makoOracleAfterTick(CallbackInfo ci) {
		Oracle.get().afterTick((Minecraft) (Object) this);
	}
}
