import { prisma } from '../lib/prisma.js';

export default async function handler(req, res) {
  const { email, name } = req.body;
  const user = await prisma.user.create({ data: { email, name, role: 'customer' } });
  res.json({ id: user.id });
}
