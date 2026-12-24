import { pool } from './db.js';

/** Counts a call of this person today, and says whether there are any left. */
export async function checkLimit(user, most) {
  const { rows } = await pool.query(
    `insert into calls (person, day, count) values ($1, current_date, 1)
     on conflict (person, day) do update set count = calls.count + 1
     returning count`,
    [user.id],
  );
  return rows[0].count <= most;
}
