-- F3 schema, part 2: grants for the blend objects and the new role pr_blend (SHAA-354).
-- Source: delta data contract F3 v0.3.2 BA-01..BA-04, section 7. Role pr_blend comes from backend/db/bootstrap.sql
-- (cluster-wide, not a migration): re-run the bootstrap before this migration.
-- Least privilege: nobody gets DELETE on a new table; pr_controller still cannot read blend.output_payload (A-01);
-- pr_admin_api cannot read blend; pr_blend never sees input_payload, metadata, transaction_log or NIK and cannot UPDATE request.

-- request.blend_id is a plain identifier. The existing roles read request through column lists made at F0, so it needs an explicit grant.
-- pr_worker and pr_controller need it for the N-1 predicate (blend_id IS NULL when a webhook is planned); pr_api for polling (BL-04).

-- sync outcome and the atomic cancel (BL-06); identity columns stay untouchable (trigger as well)




