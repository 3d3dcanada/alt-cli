import Stripe from 'stripe';
import { pool } from '../lib/db.js';
const stripe = new Stripe(process.env.STRIPE_SECRET_KEY);

export default async function handler(req, res) {
  const { items } = req.body;
  const { rows: mugs } = await pool.query(
    'select id, name, price from mugs where id = any($1)',
    [items.map((item) => item.id)],
  );
  const session = await stripe.checkout.sessions.create({
    mode: 'payment',
    line_items: mugs.map((mug) => ({
      quantity: Math.min(20, Math.max(1, items.find((item) => item.id === mug.id).quantity)),
      price_data: {
        currency: 'cad',
        unit_amount: Math.round(mug.price * 100),
        product_data: { name: mug.name },
      },
    })),
  });
  res.json({ url: session.url });
}
