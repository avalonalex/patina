;; On top of corpus-good.  Two equal products, compared without computing them
;; first: the time grows much faster than the numbers do.
(theorem mul-comm-6-8 () ((@ Eq 1) Nat (Nat.mul 6 8) (Nat.mul 8 6)) ((@ Eq.refl 1) Nat (Nat.mul 6 8)))
(theorem mul-comm-10-12 () ((@ Eq 1) Nat (Nat.mul 10 12) (Nat.mul 12 10)) ((@ Eq.refl 1) Nat (Nat.mul 10 12)))
(theorem mul-comm-14-16 () ((@ Eq 1) Nat (Nat.mul 14 16) (Nat.mul 16 14)) ((@ Eq.refl 1) Nat (Nat.mul 14 16)))
