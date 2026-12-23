package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.Oracle;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundBossEventPacket;
import net.minecraft.network.protocol.game.ClientboundAnimatePacket;
import net.minecraft.network.protocol.game.ClientboundDamageEventPacket;
import net.minecraft.network.protocol.game.ClientboundEntityEventPacket;
import net.minecraft.network.protocol.game.ClientboundHurtAnimationPacket;
import net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.protocol.game.ClientboundSetPassengersPacket;
import net.minecraft.network.protocol.game.ClientboundSetEquipmentPacket;
import net.minecraft.network.protocol.game.ClientboundContainerClosePacket;
import net.minecraft.network.protocol.game.ClientboundContainerSetContentPacket;
import net.minecraft.network.protocol.game.ClientboundContainerSetDataPacket;
import net.minecraft.network.protocol.game.ClientboundContainerSetSlotPacket;
import net.minecraft.network.protocol.game.ClientboundExplodePacket;
import net.minecraft.network.protocol.game.ClientboundLevelChunkWithLightPacket;
import net.minecraft.network.protocol.game.ClientboundLightUpdatePacket;
import net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket;
import net.minecraft.network.protocol.game.ClientboundMerchantOffersPacket;
import net.minecraft.network.protocol.game.ClientboundMoveEntityPacket;
import net.minecraft.network.protocol.game.ClientboundRotateHeadPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket;
import net.minecraft.network.protocol.game.ClientboundSoundEntityPacket;
import net.minecraft.network.protocol.game.ClientboundSoundPacket;
import net.minecraft.network.protocol.game.ClientboundTeleportEntityPacket;
import net.minecraft.network.protocol.game.ClientboundOpenScreenPacket;
import net.minecraft.network.protocol.game.ClientboundSetCursorItemPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket;
import net.minecraft.network.protocol.game.ClientboundSetPlayerInventoryPacket;
import net.minecraft.network.protocol.game.ClientboundPlaceGhostRecipePacket;
import net.minecraft.network.protocol.game.ClientboundRecipeBookAddPacket;
import net.minecraft.network.protocol.game.ClientboundRecipeBookRemovePacket;
import net.minecraft.network.protocol.game.ClientboundRecipeBookSettingsPacket;
import net.minecraft.network.protocol.game.ClientboundUpdateRecipesPacket;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPacketListener.class)
public abstract class ClientPacketListenerMixin {
	@Inject(method = "handleSetEntityMotion", at = @At("HEAD"))
	private void makoOracleBeforeMotion(ClientboundSetEntityMotionPacket packet, CallbackInfo ci) {
		Oracle.get().beforeMotion();
	}

	@Inject(method = "handleSetEntityMotion", at = @At("TAIL"))
	private void makoOracleAfterMotion(ClientboundSetEntityMotionPacket packet, CallbackInfo ci) {
		Oracle.get().afterMotion();
	}

	@Inject(method = "handleExplosion", at = @At("HEAD"))
	private void makoOracleBeforeExplosion(ClientboundExplodePacket packet, CallbackInfo ci) {
		Oracle.get().beforeMotion();
		Oracle.get().received("explode", packet);
	}

	@Inject(method = "handleExplosion", at = @At("TAIL"))
	private void makoOracleAfterExplosion(ClientboundExplodePacket packet, CallbackInfo ci) {
		Oracle.get().afterMotion();
	}

	@Inject(method = "handleLevelChunkWithLight", at = @At("HEAD"))
	private void makoOracleChunk(ClientboundLevelChunkWithLightPacket packet, CallbackInfo ci) {
		Oracle.get().lightPacket("chunk", packet.getX(), packet.getZ(), packet);
	}

	@Inject(method = "handleLightUpdatePacket", at = @At("HEAD"))
	private void makoOracleLightUpdate(ClientboundLightUpdatePacket packet, CallbackInfo ci) {
		Oracle.get().lightPacket("light_update", packet.getX(), packet.getZ(), packet);
	}

	@Inject(method = "handleContainerContent", at = @At("HEAD"))
	private void makoOracleContent(ClientboundContainerSetContentPacket packet, CallbackInfo ci) {
		Oracle.get().received("container_set_content", packet);
	}

	@Inject(method = "handleContainerSetSlot", at = @At("HEAD"))
	private void makoOracleSlot(ClientboundContainerSetSlotPacket packet, CallbackInfo ci) {
		Oracle.get().received("container_set_slot", packet);
	}

	@Inject(method = "handleSetCursorItem", at = @At("HEAD"))
	private void makoOracleCursor(ClientboundSetCursorItemPacket packet, CallbackInfo ci) {
		Oracle.get().received("set_cursor_item", packet);
	}

	@Inject(method = "handleSetPlayerInventory", at = @At("HEAD"))
	private void makoOraclePlayerInventory(ClientboundSetPlayerInventoryPacket packet, CallbackInfo ci) {
		Oracle.get().received("set_player_inventory", packet);
	}

	@Inject(method = "handleOpenScreen", at = @At("HEAD"))
	private void makoOracleOpen(ClientboundOpenScreenPacket packet, CallbackInfo ci) {
		Oracle.get().received("open_screen", packet);
	}

	@Inject(method = "handleContainerClose", at = @At("HEAD"))
	private void makoOracleClose(ClientboundContainerClosePacket packet, CallbackInfo ci) {
		Oracle.get().received("container_close", packet);
	}

	@Inject(method = "handleContainerSetData", at = @At("HEAD"))
	private void makoOracleData(ClientboundContainerSetDataPacket packet, CallbackInfo ci) {
		Oracle.get().received("container_set_data", packet);
	}

	@Inject(method = "handleMerchantOffers", at = @At("HEAD"))
	private void makoOracleMerchant(ClientboundMerchantOffersPacket packet, CallbackInfo ci) {
		Oracle.get().received("merchant_offers", packet);
	}

	@Inject(method = "handleRecipeBookAdd", at = @At("HEAD"), require = 0)
	private void makoOracleRecipeAdd(ClientboundRecipeBookAddPacket packet, CallbackInfo ci) {
		Oracle.get().received("recipe_book_add", packet);
	}

	@Inject(method = "handleRecipeBookRemove", at = @At("HEAD"), require = 0)
	private void makoOracleRecipeRemove(ClientboundRecipeBookRemovePacket packet, CallbackInfo ci) {
		Oracle.get().received("recipe_book_remove", packet);
	}

	@Inject(method = "handleRecipeBookSettings", at = @At("HEAD"), require = 0)
	private void makoOracleRecipeSettings(ClientboundRecipeBookSettingsPacket packet, CallbackInfo ci) {
		Oracle.get().received("recipe_book_settings", packet);
	}

	@Inject(method = "handlePlaceRecipe", at = @At("HEAD"), require = 0)
	private void makoOracleGhostRecipe(ClientboundPlaceGhostRecipePacket packet, CallbackInfo ci) {
		Oracle.get().received("place_ghost_recipe", packet);
	}

	@Inject(method = "handleUpdateRecipes", at = @At("HEAD"))
	private void makoOracleRecipes(ClientboundUpdateRecipesPacket packet, CallbackInfo ci) {
		Oracle.get().recipes(packet);
	}

	@Inject(method = "handleMoveEntity", at = @At("HEAD"), require = 0)
	private void makoOracleMoveEntity(ClientboundMoveEntityPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("move_entity", packet);
	}

	@Inject(method = "handleSetEntityMotion", at = @At("HEAD"), require = 0)
	private void makoOracleSetEntityMotion(ClientboundSetEntityMotionPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("set_entity_motion", packet);
	}

	@Inject(method = "handleSoundEvent", at = @At("HEAD"), require = 0)
	private void makoOracleSound(ClientboundSoundPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("sound", packet);
	}

	@Inject(method = "handleSoundEntityEvent", at = @At("HEAD"), require = 0)
	private void makoOracleSoundEntity(ClientboundSoundEntityPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("sound_entity", packet);
	}

	@Inject(method = "handleMoveVehicle", at = @At("HEAD"), require = 0)
	private void makoOracleMoveVehicle(net.minecraft.network.protocol.game.ClientboundMoveVehiclePacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("move_vehicle", packet);
	}

	@Inject(method = "handleTeleportEntity", at = @At("HEAD"), require = 0)
	private void makoOracleTeleportEntity(ClientboundTeleportEntityPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("teleport_entity", packet);
	}

	@Inject(method = "handleRotateMob", at = @At("HEAD"), require = 0)
	private void makoOracleRotateHead(ClientboundRotateHeadPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("rotate_head", packet);
	}

	@Inject(method = "handleEntityPositionSync", at = @At("HEAD"), require = 0)
	private void makoOracleEntityPositionSync(ClientboundEntityPositionSyncPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("entity_position_sync", packet);
	}
	@Inject(method = "handleAddEntity", at = @At("HEAD"), require = 0)
	private void makoOracleEntityAddEntity(ClientboundAddEntityPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("add_entity", packet);
	}

	@Inject(method = "handleSetEntityData", at = @At("HEAD"), require = 0)
	private void makoOracleEntitySetEntityData(ClientboundSetEntityDataPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("set_entity_data", packet);
	}

	@Inject(method = "handleAnimate", at = @At("HEAD"), require = 0)
	private void makoOracleEntityAnimate(ClientboundAnimatePacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("animate", packet);
	}

	@Inject(method = "handleHurtAnimation", at = @At("HEAD"), require = 0)
	private void makoOracleEntityHurtAnimation(ClientboundHurtAnimationPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("hurt_animation", packet);
	}

	@Inject(method = "handleDamageEvent", at = @At("HEAD"), require = 0)
	private void makoOracleEntityDamageEvent(ClientboundDamageEventPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("damage_event", packet);
	}

	@Inject(method = "handleSetEquipment", at = @At("HEAD"), require = 0)
	private void makoOracleEntitySetEquipment(ClientboundSetEquipmentPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("set_equipment", packet);
	}

	@Inject(method = "handleEntityEvent", at = @At("HEAD"), require = 0)
	private void makoOracleEntityEntityEvent(ClientboundEntityEventPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("entity_event", packet);
	}

	@Inject(method = "handleRemoveEntities", at = @At("HEAD"), require = 0)
	private void makoOracleEntityRemoveEntities(ClientboundRemoveEntitiesPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("remove_entities", packet);
	}

	@Inject(method = "handleSetEntityPassengersPacket", at = @At("HEAD"), require = 0)
	private void makoOracleEntityPassengers(ClientboundSetPassengersPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("set_passengers", packet);
	}

	@Inject(method = "handleBossUpdate", at = @At("HEAD"), require = 0)
	private void makoOracleBossUpdate(ClientboundBossEventPacket packet, CallbackInfo ci) {
		Oracle.get().receivedEntity("boss_event", packet);
	}
}
