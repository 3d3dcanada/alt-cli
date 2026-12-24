import { pool } from '../../lib/db.js';

export default async function handler(req, res) {
  const { rows } = await pool.query('select day, total from sales order by day');
  res.json(rows);
}
