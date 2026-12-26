-- no-transaction
-- Rollback 20261121000002_f1_arsip_indeks_balikan_item.sql. Run outside a transaction (no `psql -1`), before the rollback of 20261121000001.
-- Also drops an INVALID index a failed CONCURRENTLY build left behind.
DROP INDEX CONCURRENTLY IF EXISTS data_balikan_item_kode_transaksi_idx;
