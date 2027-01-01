# 0115: The self-hosted image is signed keyless in GitHub Actions, and a license is signed as LicenseSigner

- **Status**: Accepted; supersedes the cosign key in 0044's Packaging and Key custody; amends 0044's Key custody; License files superseded by 0170
- **Date**: 2026-12-02

## Context

[0044](0044-sync-through-one-service-run-by-us-or-on-premises.md), Packaging, signs the self-hosted image `ghcr.io/tableproapp/tablepro-cloud` with cosign under an AWS KMS key and publishes the key's fingerprint, so an air-gapped site verifies offline. Licensing, Key custody, keeps that key beside the license signing key: two KMS keys, each used for nothing else, and the SaaS's role cannot sign with either.

Releases 0.1.0 to 0.6.0 were signed by hand with the KMS cosign key. License files were signed with the AWS account's root credentials. No customer runs the self-hosted image yet.

On 2026-12-02 the maintainer decided both changes below. Both are live.

## Decision

### The image

- `image.yml` in TableProApp/cloud (cloud#169) runs on a `v*` tag push. It builds, smoke-tests and pushes the image, signs it keyless through Sigstore, attests an SPDX SBOM and SLSA provenance, and verifies its own signature.
- A release verifies against one exact identity, `https://github.com/TableProApp/cloud/.github/workflows/image.yml@refs/tags/vX.Y.Z`, with issuer `https://token.actions.githubusercontent.com` and `--use-signed-timestamps`.
- 0.5.0 and 0.6.0 were signed again keyless by a `workflow_dispatch` run on `main`, so their identity ends in `@refs/heads/main`.
- An air-gapped site passes Sigstore's `trusted_root.json`, copied from a connected machine, as `--trusted-root`.
- The KMS cosign key is scheduled for deletion on 2026-12-09. The IAM role `tablepro-cloud-image-signer` and the GitHub OIDC provider in AWS are deleted.
- The commands live in the docs repository's `self-hosted/image.mdx` and in cloud's `docs/design/self-hosted.md`, Verify the image.

### License files

- The two Ed25519 KMS license keys, current and next, stay.
- A person signs as the IAM Identity Center permission set `LicenseSigner`, not root. It allows only `kms:Sign`, `kms:GetPublicKey` and `kms:DescribeKey` on the two keys, with a 1-hour session and MFA.
- Each key policy's Deny on `kms:Sign` and `kms:CreateGrant` exempts only the `AWSReservedSSO_LicenseSigner_*` role, plus root as break-glass.
- Every successful Sign emails an SNS alert. An alert for a refused Sign is being added.
- The operator runs `aws sso login --profile tablepro-license`, then `AWS_PROFILE=tablepro-license tablepro-cloud license sign ...` (cloud#167). cloud's `docs/design/operations.md`, License keys, holds the profile and the policies.

## Rationale

- No customer runs the image yet, so a new way to verify it costs no one a migration.
- Keyless leaves no image key to guard, rotate or lose.
- The certificate names the repository, the workflow and the tag, so a signature says where and from which ref the image was built. A KMS signature says only that someone with the key signed.
- A tag push releases with no hand steps.
- The apps and the server pin the license public keys, so those keys stay in KMS. Only who may sign narrows, from root to one role with three actions.

## Consequences

- A customer pins an identity and an issuer, not a key fingerprint. Each release's identity names its own tag.
- 0.1.0 to 0.4.0 carry only the KMS signature and cannot be verified once the key is deleted. No customer runs them.
- Verifying depends on Sigstore's public instance and its trusted root. An air-gapped site copies in a new `trusted_root.json` when Sigstore rotates a key.
- Whoever can push a `v*` tag to TableProApp/cloud can have `image.yml` sign a release.
- Root keeps break-glass access to the license keys, and the Sign alert reports a root Sign like any other.

## Alternatives considered

- **Keep the KMS cosign key.** A key to guard and a hand step per release, and a signature that says nothing about the source.
- **Keep signing licenses as root.** Root can do anything in the account, so it is the widest session to sign with.
