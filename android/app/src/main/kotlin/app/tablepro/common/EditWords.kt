package app.tablepro.common

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import app.tablepro.R

/** What is wrong with a value a person typed, by the core's code for it. */
@Composable
internal fun fieldProblem(code: String): String =
    EDIT_WORDS[code]?.let { stringResource(it) } ?: stringResource(R.string.error_code, code)

/** The core's codes for a change it refuses. */
internal val EDIT_WORDS: Map<String, Int> =
    mapOf(
        "edit.required" to R.string.edit_required,
        "edit.invalid_integer" to R.string.edit_invalid_integer,
        "edit.integer_out_of_range" to R.string.edit_integer_out_of_range,
        "edit.invalid_float" to R.string.edit_invalid_number,
        "edit.invalid_decimal" to R.string.edit_invalid_number,
        "edit.precision_exceeded" to R.string.edit_precision_exceeded,
        "edit.scale_exceeded" to R.string.edit_scale_exceeded,
        "edit.invalid_boolean" to R.string.edit_invalid_boolean,
        "edit.invalid_uuid" to R.string.edit_invalid_uuid,
        "edit.invalid_json" to R.string.edit_invalid_json,
        "edit.invalid_date" to R.string.edit_invalid_date,
        "edit.invalid_time" to R.string.edit_invalid_time,
        "edit.time_out_of_range" to R.string.edit_time_out_of_range,
        "edit.invalid_timestamp" to R.string.edit_invalid_timestamp,
        "edit.invalid_offset_timestamp" to R.string.edit_invalid_offset_timestamp,
        "edit.offset_required" to R.string.edit_offset_required,
        "edit.invalid_interval" to R.string.edit_invalid_interval,
        "edit.invalid_bits" to R.string.edit_invalid_bits,
        "edit.bit_length_mismatch" to R.string.edit_bit_length_mismatch,
        "edit.invalid_bytes" to R.string.edit_invalid_bytes,
        "edit.unknown_enum_label" to R.string.edit_unknown_enum_label,
        "edit.not_editable" to R.string.edit_not_editable,
        "edit.no_default" to R.string.edit_no_default,
        "edit.read_only_connection" to R.string.edit_read_only_connection,
        "edit.no_primary_key" to R.string.edit_no_primary_key,
        "edit.key_unreadable" to R.string.edit_key_unreadable,
        "edit.columns_changed" to R.string.edit_columns_changed,
        "edit.safe_mode_changed" to R.string.edit_safe_mode_changed,
        "edit.not_as_planned" to R.string.edit_not_as_planned,
    )
