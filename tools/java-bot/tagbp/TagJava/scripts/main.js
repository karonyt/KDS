// Earth の頭上の称号と同じ形（改行のある Player.nameTag）を入った人に付ける。looks.js の title 試験用
import { world, system } from "@minecraft/server";
world.afterEvents.playerSpawn.subscribe(({ player }) => {
  system.runTimeout(() => {
    player.nameTag = `§6[称号テスト]§r\n${player.name}`;
  }, 20);
});
