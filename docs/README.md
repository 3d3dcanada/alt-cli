# Documentation

## Using Alt

- [Installation and updates](INSTALLATION.md): prerequisites, source/CI packages,
  first launch, state, rollback and uninstalling.
- [Try this version on your computer](PC_TRIAL.md): one script and an hour, apart from the Alt you use.
- [Sources](SOURCES.md): subscriptions, API keys, local models, switching and council.
- [Workspace guide](WORKSPACE_GUIDE.md): pages, editing, terminal jobs, models and
  hardware, checks, context, tools and recovery.
- [Command-line guide](CLI.md): profiles, headless runs, jobs, verification and exports.
- [Troubleshooting](TROUBLESHOOTING.md): practical next steps for common failures.
- [Verification contracts](VERIFICATION_CONTRACTS.md): exactly what check results prove.
- [Model/runtime qualification](QUALIFICATION.md): measurements and physical test procedures.
- [Compatibility record](COMPATIBILITY.md): adapter, runtime, model and hardware evidence.
- [Small-model workflows](SMALL_MODEL_USAGE.md): explicit inference controls,
  host plans, executable skills, reviewed candidates and experimental analysis.

## Developing and evaluating

- [Switchboard work orders](WORK_ORDERS_SWITCHBOARD.md): S01–S17, results and open items.
- [0.7 owner-PC handoff](PC_HANDOFF_0.7.md): A08 CUDA 12 runtime and the A10 matched re-run.
- [0.7 work orders and board](WORK_ORDERS_0.7.md): A01–A10, open audit items
  B01–B21 and harvested H01–H02, from the
  [2026-10-08 PC model trial](research/2026-10-08-pc-model-trial/README.md).
- [Final beta 3 audit](FINAL_AUDIT_2026-10-08.md) and
  [F01–F14 work orders](FINAL_PASS_WORK_ORDERS.md): findings, bounded reproductions
  and acceptance criteria.
- [Small-model implementation plan](SMALL_MODEL_IMPLEMENTATION_PLAN.md): combined
  harness/reasoning work orders and 7B/9B Q4 qualification.
- [Small-model delivery](SMALL_MODEL_DELIVERY.md): implemented work orders,
  retained checks and live failures, and outstanding training/quality gates.
- [Repair reliability work orders](REPAIR_WORK_ORDERS.md): compact context,
  scalar/line-array edits, current-source feedback and matched CPU qualification.
- [Training handoff](../training/README.md): reviewed data, SFT starter and export gates.
- [Contributing](../CONTRIBUTING.md) and [architecture](ARCHITECTURE.md).
- [Cloud setup](CLOUD_SETUP.md) for the prepared `/workspace` environment.
- [Implementation and validation](IMPLEMENTATION.md), with [0.5 evidence](evidence/v5/README.md).
- [Five audit work orders](WORK_ORDERS_0.5.md) and [earlier product work orders](WORK_ORDERS.md).
- [Coding-task matrices](EVALUATION_MATRIX.md) and [live evaluations](LIVE_EVALUATION.md).
- [Novice acceptance protocol](NOVICE_ACCEPTANCE.md); actual sessions remain pending.
- [Changelog](../CHANGELOG.md), [security reports](../SECURITY.md) and
  [third-party provenance](../THIRD_PARTY.md).

## Research and history

- [Research index](research/README.md): candidate bases, models and source references.
- [Product experience](PRODUCT_EXPERIENCE.md), [build plan](BUILD_PLAN.md) and
  [controlled workflows](CONTROLLED_WORKFLOWS.md).
- [0.4.1 audit](AUDIT_0.4.1.md), [0.4.1 implementation](IMPLEMENTATION_0.4.1.md),
  [0.3 implementation](IMPLEMENTATION_0.3.md) and [0.2 implementation](IMPLEMENTATION_0.2.md).
- [Historical next-release proposal](NEXT_RELEASE.md).

Historical reports describe the build tested at that time, including cloud-local
paths and unpublished artifacts. Their raw evidence is retained rather than
rewritten to match today's checkout. Current setup instructions live in Installation;
current feature/test status lives in Implementation. Neither source publication
nor a passing CI run automatically closes model, hardware or human acceptance gates.

## Alt 0.6

- [Current implementation and acceptance](IMPLEMENTATION_0.6.md), with [0.6 evidence](evidence/v6/README.md)
- [Work orders](WORK_ORDERS_0.6.md)
- [PC test guide](PC_TESTING.md)
- [Beta 2 work orders](PC_READY_WORK_ORDERS.md)
- [Beta release notes](releases/0.6.0-beta.2.md)
