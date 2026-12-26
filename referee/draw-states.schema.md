# Halo 3 draw capture, schema 1

Made by `pack_captures.py` from a run of the original engine with `--draws`.
All enum numbers are the Direct3D 11 / DXGI header values, unchanged
(for example format 28 is `DXGI_FORMAT_R8G8B8A8_UNORM`, topology 5 is a triangle strip).

## draw-states.json

| Field | Meaning |
| --- | --- |
| `states[]` | One entry per different pipeline. States with equal contents are merged. |
| `.id` | Number used everywhere else in the set |
| `.call` | 1 DrawIndexed, 2 Draw, 3 DrawIndexedInstanced, 4 DrawInstanced, 5 and 6 the indirect forms, 100 Dispatch (compute, only `compute` is set) |
| `.vertex`, `.pixel`, `.geometry`, `.hull`, `.domain`, `.compute` | SHA-256 of the DXBC bytecode exactly as the engine passed it, or null. The file is `shaders/HASH.dxbc` |
| `.input_layout` | Index into `input_layouts`, or null when the shader makes its own vertices |
| `.strides` | Vertex buffer stride for slots 0 to 7, null when the layout does not read that slot |
| `.topology`, `.index_format`, `.sample_mask` | As bound. `index_format` is 0 for calls without an index buffer |
| `.rasterizer`, `.blend`, `.depth_stencil` | The state object's description, or null for the Direct3D default |
| `.targets[0..7]`, `.depth_target` | `view_format` (what the pipeline must use), `resource_format`, `samples`, size |
| `.stencil_ref_first`, `.blend_factor_first`, `.first_tick`, `.first_frame` | Values at the first draw only. They are not part of the pipeline |
| `.draws` | How many draws used it in this run |
| `input_layouts[]` | Elements as given to CreateInputLayout. `offset` 4294967295 means "directly after the previous element". `signature_shader` is the hash of the bytecode it was checked against |
| `draw_lists_by_presented_frame` | For the last frames recorded: ordered `[state id, vertex or index count]` |
| `reference_frames[]` | PNG of the finished frame, named by game tick |

`shaders.json` lists every shader the engine created, used or not. Only used ones are saved as files.

## samples.json and blobs/

Complete single draws, to repeat elsewhere and compare pixels. Each holds the
arguments of the call, vertex and index buffers, viewports, scissors, constants,
textures and samplers of both stages, and all render targets `before` and `after`.
Data is in `blobs/SHA256.bin`. Texture parts are ordered mip first, then array slice,
each with its own `row_pitch` (block-compressed formats have one row per 4 lines).
`constant_count` 0 means the whole buffer. `arguments` follow the Direct3D call's order.

`changed` says whether the draw altered any target. The recorder tries up to six draws of a
pipeline to find one that does. A draw that is still `false` was hidden or off-screen in
every try: it only shows that the pipeline builds and draws nothing there.

A pass is: draw on top of `before`, compare with `after`.

## Not recorded

Deferred contexts (the run log says if any were made), unordered-access targets bound
beside render targets, and the contents of multisampled textures.

## `pipelines.json`

Written by `combine_captures.py` over several captures. One entry for each different
thing Metal has to build: shaders, layout elements and strides in use, topology class,
blend, sample mask, target formats and sample count. `states` lists where it was used
as `[capture, state id]`, and those states hold the rest (rasterizer, depth, sizes).
