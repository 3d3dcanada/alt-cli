import Stripe from 'stripe';
const stripe = new Stripe(process.env.STRIPE_SECRET_KEY);

export default async function handler(req, res) {
  const { items } = req.body;
  const session = await stripe.checkout.sessions.create({
    mode: 'payment',
    line_items: items.map((item) => ({
      quantity: item.quantity,
      price_data: {
        currency: 'cad',
        unit_amount: Math.round(item.price * 100),
        product_data: { name: item.name },
      },
    })),
  });
  res.json({ url: session.url });
}
