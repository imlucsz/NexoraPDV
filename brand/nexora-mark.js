// NEXORA brand mark — voxel "N" monogram on a dark plinth.
// Sculpted for ink-studio; render a 3s turntable loop with:
//   node C:\Tools\ink-studio\cli\ink-studio.js clip brand/nexora-mark.js \
//     --from 0 --to 3 --fps 24 --camera-orbit 360 --out brand/out/mark-loop.apng
module.exports = ({ makeBuilder, makeSculpt, KIT: K }) => ({
  id: 'nexora-mark',
  name: 'NEXORA N monogram',
  seed: 11,
  build(seed) {
    // charcoal -> slate -> violet accent ramp -> highlight
    const palette = [0x0b0e14, 0x1a2230, 0x2e3d52, 0x51687f, 0x7b5cff, 0xa48dff, 0xe6dfff];
    const B = makeBuilder(seed, palette);
    const S = K.sculpt(makeSculpt(B));

    const dark = { r: [1, 2, 3] };
    const violet = { r: [4, 5, 6] };
    const violetHi = { r: [5, 6, 6] }; // diagonal reads brighter

    // 5x7 pixel-font "N" (X = lit cell), top row = highest y
    const MAP = [
      'X...X',
      'XX..X',
      'XX..X',
      'X.X.X',
      'X..XX',
      'X..XX',
      'X...X',
    ];
    const cell = 0.34;           // cube edge
    const depth = 0.30;          // half-depth of the extrusion
    const rows = MAP.length, cols = MAP[0].length;
    const x0 = -((cols - 1) * cell) / 2;
    const yTop = 2.55;           // top of the letter

    for (let r = 0; r < rows; r++) {
      for (let c = 0; c < cols; c++) {
        if (MAP[r][c] !== 'X') continue;
        const x = x0 + c * cell;
        const y = yTop - r * cell;
        const onPillar = c === 0 || c === cols - 1;
        S.box([x, y, 0], [cell / 2, cell / 2, depth], onPillar ? violet : violetHi, { res: 0.075, rd: 0.028 });
      }
    }

    // plinth
    S.box([0, -0.14, 0], [1.35, 0.14, 0.95], dark, { res: 0.1, rd: 0.09 });
    S.box([0, 0.0, 0], [1.15, 0.02, 0.75], { r: [2, 3, 3] }, { res: 0.09, rd: 0.02 });

    S.bake();

    return B.finish({
      cam: { target: [0, 1.25, 0], dist: 7.5, pitch: 0.32, yaw: 0.6 },
      detail: 15,
      dither: 0.22,
      radius: 6
    });
  }
});
