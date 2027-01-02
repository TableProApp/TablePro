# 0171: The signing keys leave AWS KMS for encrypted files

- **Status**: Accepted; supersedes 0044's Key custody and 0115's License files; amends 0047 and 0050
- **Date**: 2027-01-02

## Context

[0044](0044-sync-through-one-service-run-by-us-or-on-premises.md), Key custody, keeps the license signing key in AWS KMS, and [0115](0115-the-self-hosted-image-is-signed-keyless-and-a-license-is-signed-as-licensesigner.md) has a person sign as `LicenseSigner`. The reserve of tablepro.app's entitlement key was in KMS too.

KMS never gives a key out. A reserve there is lost with the AWS account, and it can't sign anywhere else. A license is signed a few times a year, for which the account carried a role, key policies, a trail and alerts. No customer's file was ever signed with the KMS license keys.

## Decision

- **A license is signed with an offline key.** The key file is encrypted with age, and `license sign --key-file` in TableProApp/cloud opens it in memory on the operator's Mac. No server and no cloud account holds it.
- **Two new license keys replace the KMS keys** in the apps and the server: `dwkbnkuxajnrA5zoT6MQvbI0r2BR4KdpESXc7dkM9ec` signs, and `BJm_UhRp3jS3mPRh-WYjZpfMV0Co8aMdm1I7WirJlpU` is its reserve. The KMS keys `Yo4CIBJnxzUMSLPnsLId8ngVVe5xuZgHkOU9Z-Hgo04` and `J5yCP_8iTKHyXvyYQ9y4-D2-Z_U4hbtGDvwkfzv57R0` leave the list.
- **tablepro.app's entitlement key stays** `wLT5qcqj3sxp-0NB_21spMxboiyTAW1BwmsXhhgA-XA`, a file on the server. Its reserve is a new offline key, `D16H9PFkl4LLtie3JmnPP_0vv_USl1OAmf9l11tjFD8`, in place of the KMS key `0yrmf39RwtTR9HU4gTiEcxcH-aFy18sSrj92_mwL7vI`, which never signed.
- The keys are in `core/crates/account/src/license_keys.rs` and `entitlement_keys.rs`, so every app on the core carries the same ones. cloud's `docs/design/operations.md`, Keys, has the steps.

What stays from 0044: two license keys in every build, a list of revoked `kid` values that ships with updates, license keys apart from entitlement keys, and a person who signs each request.

## Consequences

- An app or server release from before this takes no license file signed with a new key. A self-hosted install needs both from after it.
- An entitlement signed with the current key verifies in old and new apps alike.
- Nothing outside the operator's Mac reports a signature, as the alert on `kms:Sign` did. The record is tablepro.app's ledger and the Mac's journal.
- Whoever has a key file and the age identity can sign. A leaked key is replaced by its reserve, and the next release revokes its `kid`.
- Losing every copy of a file, or of the age identity, loses the key. The files are kept in two places.

## Alternatives considered

- **Keep the reserves in KMS.** Nobody can copy them, but a switch to one depends on the same account on the worst day.
- **A hardware key.** Ed25519 support differs by device, and a second copy needs a second device.
