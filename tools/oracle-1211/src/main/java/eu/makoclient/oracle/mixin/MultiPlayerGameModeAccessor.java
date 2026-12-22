package eu.makoclient.oracle.mixin;

import net.minecraft.client.multiplayer.MultiPlayerGameMode;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.phys.BlockHitResult;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(MultiPlayerGameMode.class)
public interface MultiPlayerGameModeAccessor {
	/** What a right click on a block does on the client, without the packet. */
	@Invoker("performUseItemOn")
	InteractionResult makoUseOn(LocalPlayer player, InteractionHand hand, BlockHitResult hit);

	@Accessor("isDestroying")
	boolean makoBreaking();

	@Accessor("isDestroying")
	void makoSetBreaking(boolean value);

	@Accessor("destroyDelay")
	int makoCooldown();

	@Accessor("destroyDelay")
	void makoSetCooldown(int value);

	@Accessor("destroyProgress")
	float makoProgress();

	@Accessor("destroyProgress")
	void makoSetProgress(float value);

	@Accessor("destroyBlockPos")
	BlockPos makoBreakingPos();

	@Accessor("destroyBlockPos")
	void makoSetBreakingPos(BlockPos value);
}
