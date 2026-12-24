import { prisma } from '../lib/prisma.js';
import { requireUser } from '../lib/session.js';

const PACKS = { small: 100, large: 500 };

export default async function handler(req, res) {
  const user = await requireUser(req);
  const paid = await prisma.payment.findFirst({ where: { userId: user.id, used: false } });
  if (!paid) return res.status(402).end();
  await prisma.$transaction([
    prisma.payment.update({ where: { id: paid.id }, data: { used: true } }),
    prisma.profile.update({
      where: { id: user.id },
      data: { credits: { increment: PACKS[paid.pack] } },
    }),
  ]);
  res.json({ ok: true });
}
