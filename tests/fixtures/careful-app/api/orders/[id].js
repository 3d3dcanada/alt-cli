import { pool } from '../../lib/db.js';
import { requireUser } from '../../lib/session.js';

export default async function handler(req, res) {
  const user = await requireUser(req);
  const { rows } = await pool.query(
    'select * from orders where id = $1 and customer_id = $2',
    [req.query.id, user.id],
  );
  if (!rows.length) return res.status(404).end();
  res.json(rows[0]);
}
