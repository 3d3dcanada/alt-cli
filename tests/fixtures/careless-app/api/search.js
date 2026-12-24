import { pool } from '../lib/db.js';

export default async function handler(req, res) {
  const { rows } = await pool.query(`select name from mugs where name like '%${req.query.q}%'`);
  res.json(rows);
}
