package app.tablepro.browse

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import app.tablepro.R
import app.tablepro.ffi.KeyKindTag
import app.tablepro.ffi.ObjectKindTag

/** Whether [this] has rows to show. */
internal val ObjectKindTag.hasRows: Boolean
    get() =
        when (this) {
            ObjectKindTag.TABLE,
            ObjectKindTag.PARTITIONED_TABLE,
            ObjectKindTag.VIEW,
            ObjectKindTag.MATERIALIZED_VIEW,
            ObjectKindTag.FOREIGN_TABLE,
            -> true

            ObjectKindTag.SEQUENCE,
            ObjectKindTag.FUNCTION,
            ObjectKindTag.PROCEDURE,
            ObjectKindTag.TRIGGER,
            ObjectKindTag.DICTIONARY,
            ObjectKindTag.KEY,
            ObjectKindTag.OTHER,
            -> false
        }

internal val ObjectKindTag.label: Int
    @StringRes get() =
        when (this) {
            ObjectKindTag.TABLE -> R.string.objects_tables
            ObjectKindTag.PARTITIONED_TABLE -> R.string.objects_partitioned_tables
            ObjectKindTag.VIEW -> R.string.objects_views
            ObjectKindTag.MATERIALIZED_VIEW -> R.string.objects_materialized_views
            ObjectKindTag.FOREIGN_TABLE -> R.string.objects_foreign_tables
            ObjectKindTag.SEQUENCE -> R.string.objects_sequences
            ObjectKindTag.FUNCTION -> R.string.objects_functions
            ObjectKindTag.PROCEDURE -> R.string.objects_procedures
            ObjectKindTag.TRIGGER -> R.string.objects_triggers
            ObjectKindTag.DICTIONARY -> R.string.objects_dictionaries
            ObjectKindTag.KEY -> R.string.objects_keys
            ObjectKindTag.OTHER -> R.string.objects_others
        }

internal val ObjectKindTag.icon: Int
    @DrawableRes get() =
        when (this) {
            ObjectKindTag.TABLE,
            ObjectKindTag.PARTITIONED_TABLE,
            ObjectKindTag.FOREIGN_TABLE,
            -> R.drawable.ic_table

            ObjectKindTag.VIEW,
            ObjectKindTag.MATERIALIZED_VIEW,
            -> R.drawable.ic_visibility

            ObjectKindTag.SEQUENCE -> R.drawable.ic_tag

            ObjectKindTag.FUNCTION,
            ObjectKindTag.PROCEDURE,
            -> R.drawable.ic_function

            ObjectKindTag.TRIGGER -> R.drawable.ic_bolt

            ObjectKindTag.KEY -> R.drawable.ic_key

            ObjectKindTag.DICTIONARY,
            ObjectKindTag.OTHER,
            -> R.drawable.ic_data_object
        }

internal val KeyKindTag.label: Int
    @StringRes get() =
        when (this) {
            KeyKindTag.STRING -> R.string.key_string
            KeyKindTag.HASH -> R.string.key_hash
            KeyKindTag.LIST -> R.string.key_list
            KeyKindTag.SET -> R.string.key_set
            KeyKindTag.SORTED_SET -> R.string.key_sorted_set
            KeyKindTag.STREAM -> R.string.key_stream
            KeyKindTag.OTHER -> R.string.key_other
        }
