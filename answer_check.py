import re

import numpy as np
import pandas as pd
from sklearn.feature_extraction.text import TfidfVectorizer
from sklearn.linear_model import LogisticRegression

# The Stack Exchange dataset pairs about a quarter of the questions with an answer
# from a different question. A stray answer looks like a random answer from the
# same site, so a model is trained to tell real pairs from shuffled pairs, and the
# share of shuffled-looking pairs at each score gives the chance that a post's
# answer is a stray.

TECHNICAL = re.compile(r"[A-Za-z0-9_.+-]*[0-9_./+-][A-Za-z0-9_.+-]*")
WORD = re.compile(r"[A-Za-z][A-Za-z0-9_.+-]{2,}")
RARE_LIMIT = 50
BINS = 40
CUTOFF = 0.5


def technical_terms(text):
	terms = set()
	for word in TECHNICAL.findall(text):
		if len(word) > 3 and re.search(r"[A-Za-z]", word):
			terms.add(word.lower().strip("."))
	return terms


def words(text):
	return {word.lower() for word in WORD.findall(text)}


def features(questions, answers, word_vectors, char_vectors, counts):
	word_similarity = np.asarray(word_vectors.transform(questions).multiply(word_vectors.transform(answers)).sum(1)).ravel()
	char_similarity = np.asarray(char_vectors.transform(questions).multiply(char_vectors.transform(answers)).sum(1)).ravel()
	technical = []
	rare = []
	for question, answer in zip(questions, answers):
		in_question = technical_terms(question)
		in_answer = technical_terms(answer)
		technical.append(len(in_question & in_answer) / (1 + len(in_answer)))
		shared = [word for word in words(question) & words(answer) if counts.get(word, 0) < RARE_LIMIT]
		rare.append(len(shared))
	return np.column_stack([word_similarity, char_similarity, np.array(technical), np.log1p(np.array(rare))])


def stray_probability(real, shuffled):
	edges = np.quantile(np.concatenate([real, shuffled]), np.linspace(0, 1, BINS + 1))
	edges[-1] += 1e-9
	real_share = np.histogram(real, edges)[0] / len(real)
	shuffled_share = np.histogram(shuffled, edges)[0] / len(shuffled)
	stray_share = min(1.0, real_share[:4].sum() / max(shuffled_share[:4].sum(), 1e-9))
	chance = np.clip(stray_share * shuffled_share / np.maximum(real_share, 1e-12), 0, 1)
	chance = np.maximum.accumulate(chance[::-1])[::-1]
	position = np.clip(np.searchsorted(edges, real, side="right") - 1, 0, BINS - 1)
	return chance[position], stray_share


def find_stray_answers(posts):
	questions = posts["question"].fillna("").astype(str).reset_index(drop=True)
	answers = posts["fix"].fillna("").astype(str).reset_index(drop=True)
	both = pd.concat([questions, answers])
	word_vectors = TfidfVectorizer(stop_words="english", min_df=2, sublinear_tf=True).fit(both)
	char_vectors = TfidfVectorizer(analyzer="char_wb", ngram_range=(4, 5), min_df=3, sublinear_tf=True, max_features=300000).fit(both)
	counts = {}
	for question in questions:
		for word in words(question):
			counts[word] = counts.get(word, 0) + 1

	order = np.random.default_rng(0).permutation(len(answers))
	shuffled = answers.iloc[order].reset_index(drop=True)
	real_features = features(questions, answers, word_vectors, char_vectors, counts)
	shuffled_features = features(questions, shuffled, word_vectors, char_vectors, counts)
	model = LogisticRegression(max_iter=1000)
	model.fit(np.vstack([real_features, shuffled_features]), np.r_[np.ones(len(answers)), np.zeros(len(answers))])

	chance, stray_share = stray_probability(model.decision_function(real_features), model.decision_function(shuffled_features))
	print("Estimated share of stray answers:", str(round(stray_share * 100, 1)) + "%")
	return chance > CUTOFF
