package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.GrimControl;
import net.minecraft.client.network.ClientPlayerInteractionManager;
import net.minecraft.entity.Entity;
import net.minecraft.entity.player.PlayerEntity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPlayerInteractionManager.class)
public abstract class GrimAttackMixin {
	@Inject(method = "attackEntity", at = @At("HEAD"))
	private void makoGrimAttack(PlayerEntity player, Entity target, CallbackInfo ci) {
		GrimControl.attacked();
	}
}
