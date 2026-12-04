#pragma once
#include <stdint.h>

/* Immutable views remain valid until release. Indices use UINT32_MAX for absent
   references. Matrices and coordinates use the source glTF convention. */
typedef struct LegoVertexV1 {
    float position[3], normal[3], tangent[4], uv[2][2], color[4];
    uint16_t joints[4];
    float weights[4];
} LegoVertexV1;

typedef struct LegoPrimitiveV1 {
    const LegoVertexV1 *vertices;
    const uint32_t *indices;
    uint32_t vertex_count, index_count, material, attributes;
} LegoPrimitiveV1;

enum LegoVertexAttributes {
    LEGO_NORMAL = 1, LEGO_TANGENT = 2, LEGO_UV0 = 4,
    LEGO_UV1 = 8, LEGO_COLOR = 16, LEGO_SKIN = 32, LEGO_SKIN_SECOND_SET = 64
};
typedef struct LegoBoneInfluencesV1 { uint16_t joints[4]; float weights[4]; } LegoBoneInfluencesV1;

typedef struct LegoTextureSlotV1 { uint32_t texture, uv; } LegoTextureSlotV1;
enum LegoMaterialTexture { LEGO_BASE_COLOR, LEGO_METALLIC_ROUGHNESS, LEGO_NORMAL_MAP,
    LEGO_OCCLUSION, LEGO_EMISSIVE };
typedef struct LegoMaterialV1 {
    float base_color[4], emissive[3], metallic, roughness, normal_scale, occlusion_strength, alpha_cutoff;
    uint32_t alpha_mode, double_sided; /* 0 opaque, 1 mask, 2 blend */
    LegoTextureSlotV1 maps[5];
} LegoMaterialV1;

typedef struct LegoTextureV1 {
    const uint8_t *bytes;
    uint32_t length, format; /* 1 PNG, 2 JPEG */
    uint32_t wrap_s, wrap_t, min_filter, mag_filter; /* glTF sampler enums, 0 means default */
} LegoTextureV1;

typedef struct LegoNodeV1 {
    const char *name;
    float local[16];
    uint32_t parent, first_primitive, primitive_count, skin, flags;
} LegoNodeV1;
enum LegoModelNodeFlags { LEGO_COLLIDER_TRIANGLES = 1 };

typedef struct LegoJointV1 {
    uint32_t node;
    float inverse_bind[16];
} LegoJointV1;
typedef struct LegoSkinV1 {
    const LegoJointV1 *joints;
    uint32_t count;
} LegoSkinV1;

typedef struct LegoModelV1 {
    const LegoNodeV1 *nodes;
    const LegoPrimitiveV1 *primitives;
    const LegoSkinV1 *skins;
    const LegoMaterialV1 *materials;
    const LegoTextureV1 *textures;
    const uint32_t *roots;
    uint32_t node_count, primitive_count, skin_count, material_count, texture_count, root_count;
} LegoModelV1;

enum LegoModelResult {
    LEGO_MODEL_OK = 0, LEGO_MODEL_INVALID_ARGUMENT = -1, LEGO_MODEL_INVALID_GLB = -2,
    LEGO_MODEL_UNSUPPORTED = -3, LEGO_MODEL_LIMIT = -4, LEGO_MODEL_SKELETON_MISMATCH = -5
};

typedef struct LegoColliderTriangleV1 {
    uint32_t indices[3];
    /* Six two-bit corner selectors for min X/Y/Z then max X/Y/Z. */
    uint32_t extrema;
} LegoColliderTriangleV1;

typedef struct LegoColliderMeshV1 {
    const float (*vertices)[3];
    const LegoColliderTriangleV1 *triangles;
    uint32_t vertex_count, triangle_count;
    float min[3], max[3];
} LegoColliderMeshV1;

typedef struct LegoModelApiV1 {
    uint32_t version, size;
    int32_t (__cdecl *load_glb)(const void *bytes, uint32_t length, const LegoModelV1 **out);
    void (__cdecl *release)(const LegoModelV1 *model);
    /* Maps the GLB skin joint order to the target bone indices by exact name.
       Supply storage for skin.count entries. The output is untouched on error. */
    int32_t (__cdecl *map_skin)(const LegoModelV1 *model, uint32_t skin,
                               const char *const *target_names, uint32_t target_count,
                               uint32_t *output, uint32_t output_count);
    /* Each matrix is 16 floats, column-major. target_pose contains the posed
       target bones in model space, converted to the authored glTF basis.
       model_to_mesh is the inverse of the mesh node's posed model transform.
       Supply storage for skin.count matrices in output. */
    int32_t (__cdecl *skin_palette)(const LegoModelV1 *model, uint32_t skin,
                                   const uint32_t *mapping, uint32_t mapping_count,
                                   const float *target_pose, uint32_t target_count,
                                   const float *model_to_mesh, float *output, uint32_t output_count);
    /* Opt in to JOINTS_1 and WEIGHTS_1. Both sets are normalized together.
       The original load_glb still rejects meshes needing the second set. */
    int32_t (__cdecl *load_glb_skin8)(const void *bytes, uint32_t length, const LegoModelV1 **out);
    /* Returns one record per vertex, or NULL if the primitive has no second set. */
    const LegoBoneInfluencesV1 *(__cdecl *secondary_influences)(const LegoModelV1 *model, uint32_t primitive);
    /* Cooks one COLLIDER_ node, including parent transforms. Optional basis is
       a column-major affine transform applied after the node transform. A
       mirrored transform reverses triangle winding. Output stays valid after
       releasing the source GLB and is untouched on error. */
    int32_t (__cdecl *cook_collider)(const LegoModelV1 *model, uint32_t node,
                                    const float *basis, const LegoColliderMeshV1 **out);
    void (__cdecl *release_collider)(const LegoColliderMeshV1 *mesh);
} LegoModelApiV1;
