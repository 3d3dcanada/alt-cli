import { pool } from '../../lib/db.js';

export default async function handler(req, res) {
  const { rows } = await pool.query('select * from orders where id = $1', [req.query.id]);
  res.json(rows[0]);
}
