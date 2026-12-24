import Stripe from 'stripe';
import { pool } from '../lib/db.js';
import { rawBody } from '../lib/body.js';
const stripe = new Stripe(process.env.STRIPE_SECRET_KEY);

export default async function handler(req, res) {
  const event = stripe.webhooks.constructEvent(
    await rawBody(req),
    req.headers['stripe-signature'],
    process.env.STRIPE_WEBHOOK_SECRET,
  );
  if (event.type === 'checkout.session.completed') {
    const order = event.data.object.metadata.order;
    await pool.query('update orders set paid = true where id = $1', [order]);
  }
  res.json({ received: true });
}
