package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.GrimControl;
import net.minecraft.client.network.ClientPlayNetworkHandler;
import net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPlayNetworkHandler.class)
public abstract class GrimVelocityMixin {
	@Inject(method = "onVelocityUpdate", at = @At("HEAD"))
	private void makoGrimVelocity(EntityVelocityUpdateS2CPacket packet, CallbackInfo ci) {
		GrimControl.receivedVelocity(packet);
	}
}
