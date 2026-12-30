package app.tablepro.browse

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.ffi.EditLock
import app.tablepro.model.browse.FieldLock

/** Why rows cannot be changed. */
@Composable
internal fun lockReason(lock: EditLock): String =
    when (lock) {
        EditLock.ReadOnlyConnection -> stringResource(R.string.error_read_only)

        EditLock.NoPrimaryKey -> stringResource(R.string.lock_no_key)

        is EditLock.KeyUnreadable -> stringResource(R.string.lock_key_unreadable, lock.column)

        EditLock.ColumnsChanged -> stringResource(R.string.lock_columns_changed)

        EditLock.KeyNotShown -> stringResource(R.string.lock_key_not_shown)

        EditLock.NotOneSelect,
        EditLock.MoreThanOneTable,
        EditLock.Collapsed,
        EditLock.Untraced,
        -> stringResource(R.string.lock_not_one_table)
    }

/** Why one field of a row that can be changed cannot. */
internal val FieldLock.reason: Int
    @StringRes get() =
        when (this) {
            FieldLock.Key -> R.string.row_lock_key
            FieldLock.Filled -> R.string.row_lock_filled
            FieldLock.Kind -> R.string.row_lock_kind
            FieldLock.Long -> R.string.row_lock_long
        }
