package eu.makoclient.oracle.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import eu.makoclient.oracle.ModelRecorder;
import net.minecraft.client.renderer.SubmitNodeCollection;
import net.minecraft.client.renderer.block.MovingBlockRenderState;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** What entities hand to the renderer besides models: their blocks and leashes. */
@Mixin(SubmitNodeCollection.class)
public abstract class SubmitNodeCollectionMixin {
	@Inject(method = "submitBlock", at = @At("HEAD"))
	private void makoOracleBlock(PoseStack pose, BlockState block, int light, int overlay, int outline,
			CallbackInfo ci) {
		ModelRecorder.block(block, pose, light, overlay);
	}

	@Inject(method = "submitMovingBlock", at = @At("HEAD"))
	private void makoOracleMovingBlock(PoseStack pose, MovingBlockRenderState state, CallbackInfo ci) {
		ModelRecorder.movingBlock(state, pose);
	}

	@Inject(method = "submitLeash", at = @At("HEAD"))
	private void makoOracleLeash(PoseStack pose, EntityRenderState.LeashState leash, CallbackInfo ci) {
		ModelRecorder.leash(leash, pose);
	}
}
