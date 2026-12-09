# `packages/game`

Zero-GC 3D Game Engine Starter for Mora (Interpreter, Bundler, and `--native` C99 AOT):
- **3D Math & FPS Camera:** `Vec3`, `FpsCamera`, `vec3_{add,sub,scale,dot,cross,len,norm}`, `camera_{forward,right}`
- **Physics & Hitscan Raycasting:** `Aabb`, `Ray`, `RayHit`, `aabb_intersects`, `ray_intersect_aabb` (slab method for FPS hitscan & voxel block picking)
- **Multiplayer Netcode:** `PlayerPosPacket`, `encode_player_pos_packet`, `decode_player_pos_packet` (VarInt-framed UDP payload)
