import { prisma } from '../lib/prisma.js';
import { requireUser } from '../lib/session.js';

export default async function handler(req, res) {
  const user = await requireUser(req);
  const { fullName } = req.body;
  const profile = await prisma.profile.update({ where: { id: user.id }, data: { fullName } });
  res.json(profile);
}
