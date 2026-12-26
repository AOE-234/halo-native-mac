// The game's own shaders for the lit smoke. Included here and by `hn_shaders::lit_particles`.
pub const HULL: ShaderId = ShaderId(0x956c098a4f1187070c529576be7a189c_u128.to_be_bytes());
/// Gets the corners already projected.
pub const PROJECTED: ShaderId = ShaderId(0x82c5f4abd69d6b75ca48eaf7ab8a25e6_u128.to_be_bytes());
/// Projects each point itself.
pub const WORLD: ShaderId = ShaderId(0x7055c8005ec46742229c95013486122b_u128.to_be_bytes());
/// The two vertex shaders of the lit passes (`PASS_PARTICLE_DEFAULT` and `PASS_PARTICLE_AKILL`), each with its pixel
/// shader. Both write the seven values the hull shader hands on to registers 1 to 7.
pub const PAIRS: [(ShaderId, ShaderId); 2] = [
    (
        ShaderId(0x02337bf957fbdfcf222ca5aeb8293b5b_u128.to_be_bytes()),
        ShaderId(0x87bf13d5ac1ec83d2bf09599737d806e_u128.to_be_bytes()),
    ),
    (
        ShaderId(0x42a25d471e67cbc2c95dbc1fa88d3ab7_u128.to_be_bytes()),
        ShaderId(0x10835fdf2c2553d09f14c4c2aea11f8c_u128.to_be_bytes()),
    ),
];
