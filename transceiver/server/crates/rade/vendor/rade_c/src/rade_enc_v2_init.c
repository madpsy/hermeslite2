/* Auto generated from checkpoint checkpoint_epoch_200.pth */


#include "config.h"
/* Keep the float weights: Opus's config.h sets DISABLE_DEBUG_FLOAT, which would
   leave only the int8 copies of the quantised layers. */
#undef DISABLE_DEBUG_FLOAT

#include "rade_enc_v2_data.h"


/* (the arrays are in weights/rade_v2_enc.bin: vendor/update.sh) */

#ifndef DUMP_BINARY_WEIGHTS
int init_radeencv2(RADEEncV2 *model, const WeightArray *arrays) {
    if (linear_init(&model->enc_v2_dense1, arrays, "enc_v2_dense1_bias", NULL, NULL,"enc_v2_dense1_weights_float", NULL, NULL, NULL, 84, 64)) return 1;
    if (linear_init(&model->enc_v2_zdense, arrays, "enc_v2_zdense_bias", NULL, NULL,"enc_v2_zdense_weights_float", NULL, NULL, NULL, 864, 56)) return 1;
    if (linear_init(&model->enc_v2_gru1_input, arrays, "enc_v2_gru1_input_bias", "enc_v2_gru1_input_subias", "enc_v2_gru1_input_weights_int8","enc_v2_gru1_input_weights_float", "enc_v2_gru1_input_weights_idx", NULL, "enc_v2_gru1_input_scale", 64, 192)) return 1;
    if (linear_init(&model->enc_v2_gru1_recurrent, arrays, "enc_v2_gru1_recurrent_bias", "enc_v2_gru1_recurrent_subias", "enc_v2_gru1_recurrent_weights_int8","enc_v2_gru1_recurrent_weights_float", NULL, NULL, "enc_v2_gru1_recurrent_scale", 64, 192)) return 1;
    if (linear_init(&model->enc_v2_gru2_input, arrays, "enc_v2_gru2_input_bias", "enc_v2_gru2_input_subias", "enc_v2_gru2_input_weights_int8","enc_v2_gru2_input_weights_float", "enc_v2_gru2_input_weights_idx", NULL, "enc_v2_gru2_input_scale", 224, 192)) return 1;
    if (linear_init(&model->enc_v2_gru2_recurrent, arrays, "enc_v2_gru2_recurrent_bias", "enc_v2_gru2_recurrent_subias", "enc_v2_gru2_recurrent_weights_int8","enc_v2_gru2_recurrent_weights_float", NULL, NULL, "enc_v2_gru2_recurrent_scale", 64, 192)) return 1;
    if (linear_init(&model->enc_v2_gru3_input, arrays, "enc_v2_gru3_input_bias", "enc_v2_gru3_input_subias", "enc_v2_gru3_input_weights_int8","enc_v2_gru3_input_weights_float", "enc_v2_gru3_input_weights_idx", NULL, "enc_v2_gru3_input_scale", 384, 192)) return 1;
    if (linear_init(&model->enc_v2_gru3_recurrent, arrays, "enc_v2_gru3_recurrent_bias", "enc_v2_gru3_recurrent_subias", "enc_v2_gru3_recurrent_weights_int8","enc_v2_gru3_recurrent_weights_float", NULL, NULL, "enc_v2_gru3_recurrent_scale", 64, 192)) return 1;
    if (linear_init(&model->enc_v2_gru4_input, arrays, "enc_v2_gru4_input_bias", "enc_v2_gru4_input_subias", "enc_v2_gru4_input_weights_int8","enc_v2_gru4_input_weights_float", "enc_v2_gru4_input_weights_idx", NULL, "enc_v2_gru4_input_scale", 544, 192)) return 1;
    if (linear_init(&model->enc_v2_gru4_recurrent, arrays, "enc_v2_gru4_recurrent_bias", "enc_v2_gru4_recurrent_subias", "enc_v2_gru4_recurrent_weights_int8","enc_v2_gru4_recurrent_weights_float", NULL, NULL, "enc_v2_gru4_recurrent_scale", 64, 192)) return 1;
    if (linear_init(&model->enc_v2_gru5_input, arrays, "enc_v2_gru5_input_bias", "enc_v2_gru5_input_subias", "enc_v2_gru5_input_weights_int8","enc_v2_gru5_input_weights_float", "enc_v2_gru5_input_weights_idx", NULL, "enc_v2_gru5_input_scale", 704, 192)) return 1;
    if (linear_init(&model->enc_v2_gru5_recurrent, arrays, "enc_v2_gru5_recurrent_bias", "enc_v2_gru5_recurrent_subias", "enc_v2_gru5_recurrent_weights_int8","enc_v2_gru5_recurrent_weights_float", NULL, NULL, "enc_v2_gru5_recurrent_scale", 64, 192)) return 1;
    if (linear_init(&model->enc_v2_conv1, arrays, "enc_v2_conv1_bias", "enc_v2_conv1_subias", "enc_v2_conv1_weights_int8","enc_v2_conv1_weights_float", NULL, NULL, "enc_v2_conv1_scale", 256, 96)) return 1;
    if (linear_init(&model->enc_v2_conv2, arrays, "enc_v2_conv2_bias", "enc_v2_conv2_subias", "enc_v2_conv2_weights_int8","enc_v2_conv2_weights_float", NULL, NULL, "enc_v2_conv2_scale", 576, 96)) return 1;
    if (linear_init(&model->enc_v2_conv3, arrays, "enc_v2_conv3_bias", "enc_v2_conv3_subias", "enc_v2_conv3_weights_int8","enc_v2_conv3_weights_float", NULL, NULL, "enc_v2_conv3_scale", 896, 96)) return 1;
    if (linear_init(&model->enc_v2_conv4, arrays, "enc_v2_conv4_bias", "enc_v2_conv4_subias", "enc_v2_conv4_weights_int8","enc_v2_conv4_weights_float", NULL, NULL, "enc_v2_conv4_scale", 1216, 96)) return 1;
    if (linear_init(&model->enc_v2_conv5, arrays, "enc_v2_conv5_bias", "enc_v2_conv5_subias", "enc_v2_conv5_weights_int8","enc_v2_conv5_weights_float", NULL, NULL, "enc_v2_conv5_scale", 1536, 96)) return 1;
    return 0;
}
#endif /* DUMP_BINARY_WEIGHTS */
