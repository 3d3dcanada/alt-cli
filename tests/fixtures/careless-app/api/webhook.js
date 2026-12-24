import { pool } from '../lib/db.js';

export default async function handler(req, res) {
  const event = req.body;
  if (event.type === 'checkout.session.completed') {
    const order = event.data.object.metadata.order;
    await pool.query('update orders set paid = true where id = $1', [order]);
  }
  res.json({ received: true });
}
