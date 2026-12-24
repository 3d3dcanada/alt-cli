import { pool } from '../../lib/db.js';
import { requireAdmin } from '../../lib/session.js';

export default async function handler(req, res) {
  await requireAdmin(req);
  const { rows } = await pool.query('select day, total from sales order by day');
  res.json(rows);
}
