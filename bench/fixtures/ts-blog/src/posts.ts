export interface Post {
  slug: string;
  title: string;
  tags: string[];
}

export const posts: Post[] = [
  { slug: 'welcome', title: 'Welcome', tags: ['intro'] },
  { slug: 'local-first', title: 'Local first', tags: ['architecture'] },
];
