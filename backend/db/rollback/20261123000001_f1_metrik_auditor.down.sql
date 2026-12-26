-- Rollback of 20261123000001_f1_metrik_auditor.sql. Run as poolrouter_owner. A function and a grant, no data: nothing to
-- refuse. A controller image that still reads it fails its `metrik_platform` cycle until the images are rolled back too.
DROP FUNCTION IF EXISTS fn_admin_auditor_aktif();
